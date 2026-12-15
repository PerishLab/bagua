use super::{Completion, Failure, Pane, Transfer};
use crate::host::{metrics::micros, pane::Source};
use std::time::{Duration, Instant};
use workspace::Id;

const EXPIRY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
pub(in crate::host) enum Trace {
    Admitted {
        actor: Id,
        request: u64,
        at: Instant,
    },
    Written {
        actor: Id,
        at: Instant,
    },
    Ingested {
        actor: Id,
        at: Instant,
    },
}

impl Trace {
    fn expired(&self, now: Instant) -> bool {
        let since = match *self {
            Self::Admitted { at, .. } | Self::Written { at, .. } | Self::Ingested { at, .. } => at,
        };
        now.saturating_duration_since(since) >= EXPIRY
    }
}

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

    pub(in crate::host) fn published(
        &mut self,
        actor: Id,
        now: Instant,
        metrics: &mut protocol::wire::Pty,
    ) {
        let Some(Trace::Ingested { actor: target, at }) = self.trace else {
            return;
        };
        if target != actor {
            return;
        }
        self.trace = None;
        if now.saturating_duration_since(at) >= EXPIRY {
            return;
        }
        metrics
            .publish
            .record(micros(now.saturating_duration_since(at)));
    }
}

#[cfg(test)]
mod tests {
    use super::{Pane, Source};
    use std::time::{Duration, Instant};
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
            pane.eof = eof;
            pane.retiring = retiring;
            pane.writing = Some(Source::Reply);
            pane.replies.extend(b"late reply");
            let mut metrics = protocol::wire::Pty::default();

            pane.respond(&mut metrics);

            assert!(pane.replies.is_empty());
            assert!(pane.fault.is_none());
            assert!(pane.writing == Some(Source::Reply));
            assert_eq!(metrics.tx, 0);
        }
    }

    #[test]
    fn stages() {
        let mut pane =
            Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
        let mut metrics = protocol::wire::Telemetry::default();
        let actor = Id::new(1).unwrap();
        let observer = Id::new(2).unwrap();
        let start = Instant::now();

        pane.admitted((actor, 7), start);
        pane.admitted((actor, 8), start + Duration::from_micros(50));
        pane.written(
            (actor, 7),
            start + Duration::from_micros(300),
            &mut metrics.pty,
        );
        pane.ingest(b"", start + Duration::from_millis(1), &mut metrics)
            .unwrap();
        assert_eq!(metrics.pty.response.samples, 0);

        pane.ingest(b"a", start + Duration::from_millis(5), &mut metrics)
            .unwrap();
        pane.published(observer, start + Duration::from_millis(6), &mut metrics.pty);
        assert_eq!(metrics.pty.publish.samples, 0);

        pane.published(
            actor,
            start + Duration::from_micros(5_400),
            &mut metrics.pty,
        );

        assert_eq!(metrics.pty.write.samples, 1);
        assert_eq!(metrics.pty.write.total, 300);
        assert_eq!(metrics.pty.response.samples, 1);
        assert_eq!(metrics.pty.response.total, 4_700);
        assert_eq!(metrics.pty.publish.samples, 1);
        assert_eq!(metrics.pty.publish.total, 400);
        assert!(pane.trace.is_none());
    }

    #[test]
    fn expiry() {
        let mut pane =
            Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
        let mut metrics = protocol::wire::Telemetry::default();
        let actor = Id::new(1).unwrap();
        let start = Instant::now();

        pane.admitted((actor, 1), start);
        pane.written(
            (actor, 1),
            start + Duration::from_micros(200),
            &mut metrics.pty,
        );
        assert_eq!(metrics.pty.write.samples, 1);

        let late = start + Duration::from_secs(3);
        pane.ingest(b"x", late, &mut metrics).unwrap();
        assert_eq!(metrics.pty.response.samples, 0);
        assert!(pane.trace.is_none());

        let next = late + Duration::from_millis(10);
        pane.admitted((actor, 2), next);
        pane.written(
            (actor, 2),
            next + Duration::from_micros(150),
            &mut metrics.pty,
        );
        pane.ingest(b"y", next + Duration::from_millis(2), &mut metrics)
            .unwrap();
        pane.published(actor, next + Duration::from_secs(3), &mut metrics.pty);
        assert_eq!(metrics.pty.write.samples, 2);
        assert_eq!(metrics.pty.response.samples, 1);
        assert_eq!(metrics.pty.publish.samples, 0);
        assert!(pane.trace.is_none());

        pane.admitted((actor, 3), next + Duration::from_secs(4));
        pane.failed((actor, 3));
        assert!(pane.trace.is_none());
    }
}
