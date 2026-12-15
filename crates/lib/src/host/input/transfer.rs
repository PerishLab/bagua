use super::{Completion, Failure, Pane, Transfer};
use crate::host::{
    metrics::{Trace, micros},
    pane::Source,
};
use std::time::{Duration, Instant};
use workspace::Id;

const EXPIRY: Duration = Duration::from_secs(2);

impl Pane {
    pub(super) fn collect(
        &mut self,
        completed: &mut Vec<Completion>,
        metrics: &mut protocol::wire::Pty,
    ) {
        if matches!(&self.process, Some(crate::keeper::Runner::Kept(client)) if client.confirmed())
        {
            match self.writing {
                Some(Source::Input) => self.write(completed, metrics),
                Some(Source::Reply) => self.respond(metrics),
                None => {}
            }
        }
    }

    pub(super) fn write(
        &mut self,
        completed: &mut Vec<Completion>,
        metrics: &mut protocol::wire::Pty,
    ) {
        if self.writing == Some(Source::Reply) {
            return;
        }
        let process = self.process.as_mut().unwrap();
        let Some(write) = self.input.front_mut() else {
            return;
        };
        let result = process.write(&write.bytes[write.offset..]);
        self.writing = None;
        match result {
            Ok(Transfer::Bytes(count)) => {
                metrics.tx = metrics.tx.saturating_add(count as u64);
                write.offset += count;
                if write.offset == write.bytes.len() {
                    let write = self.input.pop_front().unwrap();
                    self.written((write.actor, write.request), Instant::now(), metrics);
                    completed.push((write.actor, write.request, Ok(())));
                } else {
                    self.writing = Some(Source::Input);
                }
            }
            Ok(Transfer::Pending) => self.writing = Some(Source::Input),
            other => {
                let error = match other {
                    Err(error) => error,
                    _ => Failure::Native.into(),
                };
                let write = self.input.pop_front().unwrap();
                self.failed((write.actor, write.request));
                completed.push((write.actor, write.request, Err(error)));
            }
        }
    }

    pub(super) fn respond(&mut self, metrics: &mut protocol::wire::Pty) {
        if self.exit.is_some() || self.eof || self.retiring {
            self.replies.clear();
            return;
        }
        if self.writing == Some(Source::Input) {
            return;
        }
        let process = self.process.as_mut().unwrap();
        let bytes = self.replies.make_contiguous();
        if bytes.is_empty() {
            return;
        }
        self.writing = None;
        match process.write(bytes) {
            Ok(Transfer::Bytes(count)) => {
                metrics.tx = metrics.tx.saturating_add(count as u64);
                self.replies.drain(..count);
                if !self.replies.is_empty() {
                    self.writing = Some(Source::Reply);
                }
            }
            Ok(Transfer::Pending) => self.writing = Some(Source::Reply),
            other => {
                self.replies.clear();
                let status = process.status();
                if status.exit.is_some() || !status.io || status.closing {
                    self.writing = Some(Source::Reply);
                } else {
                    self.fault = Some(match other {
                        Err(error) => error,
                        _ => Failure::Native.into(),
                    });
                    self.reported = false;
                }
            }
        }
    }

    pub(in crate::host) fn admitted(&mut self, key: (Id, u64), now: Instant) {
        if self.trace.is_none_or(|trace| trace.expired(now)) {
            self.trace = Some(Trace::Admitted {
                actor: key.0,
                request: key.1,
                at: now,
            });
        }
    }

    pub(in crate::host) fn written(
        &mut self,
        key: (Id, u64),
        now: Instant,
        metrics: &mut protocol::wire::Pty,
    ) {
        let Some(Trace::Admitted { actor, request, at }) = self.trace else {
            return;
        };
        if (actor, request) != key {
            return;
        }
        if now.saturating_duration_since(at) >= EXPIRY {
            self.trace = None;
            return;
        }
        metrics
            .write
            .record(micros(now.saturating_duration_since(at)));
        self.trace = Some(Trace::Written { actor, at: now });
    }

    pub(in crate::host) fn failed(&mut self, key: (Id, u64)) {
        if matches!(
            self.trace,
            Some(Trace::Admitted { actor, request, .. }) if (actor, request) == key
        ) {
            self.trace = None;
        }
    }

    pub(in crate::host) fn responded(&mut self, now: Instant, metrics: &mut protocol::wire::Pty) {
        let Some(Trace::Written { actor, at }) = self.trace else {
            return;
        };
        if now.saturating_duration_since(at) >= EXPIRY {
            self.trace = None;
            return;
        }
        metrics
            .response
            .record(micros(now.saturating_duration_since(at)));
        self.trace = Some(Trace::Ingested { actor, at: now });
    }
}

#[cfg(test)]
mod tests {
    use super::{Pane, Source};
    use crate::host::pane::Write;
    use protocol::wire::{self, Telemetry, keeper};
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };
    use workspace::Id;

    #[test]
    fn discard() {
        for (exited, eof, retiring) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut pane =
                Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
            pane.exit = exited.then_some(pty::Exit {
                code: Some(0),
                signal: None,
            });
            (pane.eof, pane.retiring, pane.writing) = (eof, retiring, Some(Source::Reply));
            pane.replies.extend(b"late reply");
            let mut metrics = protocol::wire::Pty::default();
            pane.respond(&mut metrics);
            assert!(pane.replies.is_empty() && pane.fault.is_none() && metrics.tx == 0);
        }
    }

    #[test]
    fn batch() {
        let mut payload = wire::encode(&keeper::Event::Written(1), keeper::LIMIT).unwrap();
        payload.extend(wire::encode(&keeper::Event::Output(b"a".to_vec()), keeper::LIMIT).unwrap());
        let (mut pane, ready, done) = kept(payload);
        let (mut metrics, actor, mut completed) =
            (Telemetry::default(), Id::new(1).unwrap(), Vec::new());

        pane.admitted((actor, 1), Instant::now());
        pane.input.push_back(Write {
            actor,
            request: 1,
            bytes: b"a".to_vec(),
            offset: 0,
        });
        pane.write(&mut completed, &mut metrics.pty);
        assert!(completed.is_empty());
        ready.recv_timeout(Duration::from_secs(2)).unwrap();

        pane.drain(&mut completed, &mut metrics).unwrap();
        assert_eq!(
            (
                completed.len(),
                metrics.pty.write.samples,
                metrics.pty.response.samples
            ),
            (1, 1, 1)
        );
        pane.published(actor, Instant::now(), &mut metrics.pty);
        assert_eq!(metrics.pty.publish.samples, 1);

        pane.admitted((actor, 2), Instant::now());
        pane.input.push_back(Write {
            actor,
            request: 2,
            bytes: b"b".to_vec(),
            offset: 0,
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while metrics.pty.response.samples < 2 {
            assert!(Instant::now() < deadline);
            let _ = pane.pump(&mut metrics);
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            (metrics.pty.write.samples, metrics.pty.response.samples),
            (2, 2)
        );
        pane.published(actor, Instant::now(), &mut metrics.pty);
        assert_eq!(metrics.pty.publish.samples, 2);
        drop(ready);
        drop(pane);
        done.join().unwrap();
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn kept(payload: Vec<u8>) -> (Pane, mpsc::Receiver<()>, thread::JoinHandle<()>) {
        use std::io::{Read, Write as _};
        let (client, mut peer) = crate::keeper::Client::paired(true);
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut buf = [0u8; 64];
            for _ in 0..2 {
                let _ = peer.read(&mut buf).unwrap();
                peer.write_all(&payload).unwrap();
                let _ = tx.send(());
            }
            let _ = peer.read(&mut buf);
        });
        let mut pane =
            Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
        pane.process = Some(crate::keeper::Runner::Kept(client));
        (pane, rx, handle)
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    fn kept(payload: Vec<u8>) -> (Pane, mpsc::Receiver<()>, thread::JoinHandle<()>) {
        use crate::ipc::windows::{duplex::Duplex, socket::Socket};
        let dir = tempfile::tempdir().unwrap();
        crate::ipc::secure(dir.path()).unwrap();
        let path = dir.path().canonicalize().unwrap().join("keeper.sock");
        let (mut listener, instance, (tx, rx)) =
            (Socket::bind(&path).unwrap(), [9u8; 16], mpsc::channel());
        let handle = thread::spawn(move || {
            let (_keep, deadline) = (dir, Instant::now() + Duration::from_secs(5));
            let mut link = loop {
                assert!(Instant::now() < deadline);
                if let Some(handle) = listener.accept().unwrap() {
                    break Duplex::new(handle).unwrap();
                }
                thread::sleep(Duration::from_millis(2));
            };
            let hello = keeper::Event::Hello {
                version: keeper::VERSION,
                capabilities: keeper::Capability::current(),
                pane: 1,
                instance,
                pid: 1,
                exited: None,
                receipt: true,
            };
            push(&mut link, &wire::encode(&hello, keeper::LIMIT).unwrap());
            let mut buf = [0u8; 64];
            for _ in 0..2 {
                while !matches!(link.read(&mut buf), Ok(n) if n > 0) {
                    assert!(Instant::now() < deadline);
                    thread::sleep(Duration::from_millis(2));
                }
                push(&mut link, &payload);
                let _ = tx.send(());
            }
            while !link.broken() && Instant::now() < deadline {
                if matches!(link.read(&mut buf), Ok(0)) {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
        });
        let client =
            crate::keeper::Client::attach(&path, instance, Duration::from_secs(2)).unwrap();
        let mut pane =
            Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
        pane.process = Some(crate::keeper::Runner::Kept(client));
        (pane, rx, handle)
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    fn push(link: &mut crate::ipc::windows::duplex::Duplex, data: &[u8]) {
        let (deadline, mut sent) = (Instant::now() + Duration::from_secs(2), 0);
        while sent < data.len() && Instant::now() < deadline {
            match link.write(&data[sent..]) {
                Ok(0) => break,
                Ok(count) => sent += count,
                Err(_) => thread::sleep(Duration::from_millis(2)),
            }
        }
        while link.writing() && Instant::now() < deadline {
            let _ = link.flush();
            thread::sleep(Duration::from_millis(2));
        }
    }
}
