use super::{
    Host,
    pane::{Pane, Write},
};
use protocol::{
    Failure, Input, Status,
    wire::{Fault, Message},
};
use pty::{CHUNK, Transfer};
use workspace::{Id, State};

type Completion = (Id, u64, Result<(), Fault>);

impl Host {
    pub(super) fn send(
        &mut self,
        actor: Id,
        request: u64,
        data: (Id, Input),
    ) -> Result<(), Failure> {
        let (id, input) = data;
        self.world.input(actor, id)?;
        input.check()?;
        {
            let pane = self.panes.get(&id).ok_or(Failure::Target)?;
            if pane.eof || pane.retiring || pane.process.is_none() {
                return Err(Failure::Native);
            }
        }
        self.align(id)?;
        let pane = self.panes.get_mut(&id).ok_or(Failure::Target)?;
        let bytes = pane
            .engine
            .encode(input.borrow())
            .map_err(|_| Failure::Payload)?;
        if pane.input.len() >= 16 || pane.queued() + bytes.len() > 65_536 {
            return Err(Failure::Capacity);
        }
        pane.input.push_back(Write {
            actor,
            request,
            bytes,
            offset: 0,
        });
        self.reply(actor, request, Ok(Status::Admitted))
    }

    pub(super) fn pump(&mut self) -> Result<(), Failure> {
        let ids: Vec<_> = self.panes.keys().copied().collect();
        for id in ids {
            let pane = self.panes.get_mut(&id).unwrap();
            let before = self.observer.as_ref().map(|_| pane.facts());
            let completions = pane.pump(&mut self.telemetry);
            if let Some(burst) = &pane.burst {
                self.tracker.sync(burst.record);
                if burst.closed {
                    pane.burst = None;
                }
            }
            if pane.tracked != pane.engine.revision() {
                pane.tracked = pane.engine.revision();
                let engine = &mut self.telemetry.terminal;
                engine.revisions = engine.revisions.saturating_add(1);
                engine.coalesced = engine.coalesced.saturating_add(u64::from(pane.holding()));
            }
            if let Some(exit) = pane.exit
                && self
                    .world
                    .pane(id)
                    .is_some_and(|p| p.state() == State::Running)
            {
                self.world.observe(id, State::Exited(exit.code))?;
            }
            let message = pane.notice(id);
            let events = before.map(|before| pane.changes(id, before));
            if let Some(events) = events {
                for event in events.into_iter().flatten() {
                    self.emit(event);
                }
            }
            for (actor, request, result) in completions {
                self.complete(actor, request, result)?;
            }
            if let Some(message) = message {
                self.announce(id, message)?;
            }
        }
        Ok(())
    }
}

impl Pane {
    fn notice(&mut self, id: Id) -> Option<Message> {
        if self.reported {
            return None;
        }
        if matches!((self.exit, self.eof, &self.fault), (None, false, None)) {
            return None;
        }
        self.reported = true;
        Some(self.observation(id))
    }

    pub(super) fn observation(&self, id: Id) -> Message {
        Message::Process {
            pane: id,
            io: self
                .process
                .as_ref()
                .is_some_and(|process| process.status().io),
            closing: self.retiring && self.process.is_some(),
            exited: self.exit.is_some(),
            code: self.exit.and_then(|e| e.code),
            signal: self.exit.and_then(|e| e.signal),
            eof: self.eof,
            fault: self.fault.clone(),
        }
    }

    fn pump(&mut self, metrics: &mut protocol::wire::Telemetry) -> Vec<Completion> {
        let mut completed = Vec::new();
        if self.process.is_none() {
            self.reconcile(std::time::Instant::now());
            return completed;
        }
        if self.retiring {
            self.cancel(&mut completed);
        } else {
            self.write(&mut completed, &mut metrics.pty);
            if let Err(error) = self.drain(metrics) {
                self.fault = Some(error);
                self.reported = false;
                self.retiring = true;
                self.cancel(&mut completed);
                if let Err(error) = self.process.as_mut().unwrap().retire() {
                    self.cleanup = Some(error.clone());
                    self.fault = Some(error);
                }
            } else if self.engine.synchronized() {
                let now = std::time::Instant::now();
                let at = self
                    .held
                    .get_or_insert(now + std::time::Duration::from_millis(16));
                self.released = now >= *at;
            } else {
                self.held = None;
                self.released = false;
            }
        }
        let process = self.process.as_mut().unwrap();
        let observation = process.observe();
        let encoded = process.encoded();
        metrics.pty.encoded = metrics
            .pty
            .encoded
            .saturating_add(encoded.saturating_sub(self.encoded));
        self.encoded = encoded;
        match observation {
            Ok(Some(exit)) => {
                if self.exit.is_none() {
                    self.reported = false;
                }
                self.exit = Some(exit);
            }
            Ok(None) => {}
            Err(error) => {
                if self.retiring {
                    self.cleanup = Some(error.clone());
                }
                if self.fault.as_ref() != Some(&error) {
                    self.fault = Some(error);
                    self.reported = false;
                }
            }
        }
        if self.exit.is_some() && (self.eof || self.retiring) {
            self.cancel(&mut completed);
            self.process = None;
        }
        self.reconcile(std::time::Instant::now());
        completed
    }

    fn write(&mut self, completed: &mut Vec<Completion>, metrics: &mut protocol::wire::Pty) {
        let process = self.process.as_mut().unwrap();
        let Some(write) = self.input.front_mut() else {
            return;
        };
        let result = process.write(&write.bytes[write.offset..]);
        match result {
            Ok(Transfer::Bytes(count)) => {
                metrics.tx = metrics.tx.saturating_add(count as u64);
                write.offset += count;
                if write.offset == write.bytes.len() {
                    let write = self.input.pop_front().unwrap();
                    completed.push((write.actor, write.request, Ok(())));
                }
            }
            Ok(Transfer::Pending) => {}
            other => {
                let error = match other {
                    Err(error) => error,
                    _ => Failure::Native.into(),
                };
                let write = self.input.pop_front().unwrap();
                completed.push((write.actor, write.request, Err(error)));
            }
        }
    }

    fn respond(&mut self, metrics: &mut protocol::wire::Pty) {
        let process = self.process.as_mut().unwrap();
        let bytes = self.replies.make_contiguous();
        if bytes.is_empty() {
            return;
        }
        match process.write(bytes) {
            Ok(Transfer::Bytes(count)) => {
                metrics.tx = metrics.tx.saturating_add(count as u64);
                self.replies.drain(..count);
            }
            Ok(Transfer::Pending) => {}
            other => {
                self.fault = Some(match other {
                    Err(error) => error,
                    _ => Failure::Native.into(),
                });
                self.reported = false;
                self.replies.clear();
            }
        }
    }

    fn drain(&mut self, metrics: &mut protocol::wire::Telemetry) -> Result<(), Fault> {
        let mut bytes = [0; CHUNK];
        for _ in 0..8 {
            self.respond(&mut metrics.pty);
            if self.eof || self.replies.len() > 65_536 {
                return Ok(());
            }
            match self.process.as_mut().unwrap().read(&mut bytes)? {
                Transfer::Bytes(count) => {
                    metrics.pty.reads = metrics.pty.reads.saturating_add(1);
                    metrics.pty.rx = metrics.pty.rx.saturating_add(count as u64);
                    metrics.pty.short = metrics
                        .pty
                        .short
                        .saturating_add(u64::from(count < bytes.len()));
                    self.ingest(&bytes[..count], std::time::Instant::now(), metrics)?;
                }
                Transfer::Eof => {
                    self.eof = true;
                    self.reported = false;
                    return Ok(());
                }
                Transfer::Pending => return Ok(()),
            }
        }
        Ok(())
    }

    pub(super) fn ingest(
        &mut self,
        bytes: &[u8],
        now: std::time::Instant,
        metrics: &mut protocol::wire::Telemetry,
    ) -> Result<(), Fault> {
        let started = std::time::Instant::now();
        let mut scrolled = 0u64;
        let mut clears = 0u64;
        let mut primary = 0u64;
        let mut rewinds = 0u64;
        let mut synchronized = false;
        for chunk in bytes.chunks(terminal::CHUNK) {
            let prior = self.engine.position().y;
            let report = self
                .engine
                .feed(chunk)
                .map_err(|_| Fault::from(Failure::Payload))?;
            let current = self.engine.position().y;
            self.replies.extend(report.replies);
            self.unsupported = self.unsupported.saturating_add(report.unsupported);
            self.bells = self.bells.saturating_add(report.bells);
            scrolled = scrolled.saturating_add(report.scrolled);
            clears = clears.saturating_add(report.clears);
            primary = primary.saturating_add(report.primary);
            rewinds = rewinds.saturating_add(u64::from(current < prior));
            synchronized |= report.synchronized;
        }
        metrics
            .terminal
            .feed
            .record(super::metrics::micros(started.elapsed()));
        let count = bytes.len() as u64;
        metrics.terminal.bytes = metrics.terminal.bytes.saturating_add(count);
        metrics.terminal.scrolled = metrics.terminal.scrolled.saturating_add(scrolled);
        metrics.terminal.clears = metrics.terminal.clears.saturating_add(clears);
        self.record(now, count, [scrolled, clears, rewinds]);
        if !bytes.is_empty() {
            self.defer(now, [primary, scrolled], synchronized);
        }
        let total = self.bytes.saturating_add(count);
        if matches!(self.process, Some(crate::keeper::Runner::Kept(_))) {
            let bound = crate::keeper::REPLAY as u64;
            let evicted = total.saturating_sub(bound) - self.bytes.saturating_sub(bound);
            metrics.pty.evicted = metrics.pty.evicted.saturating_add(evicted);
        }
        self.bytes = total;
        Ok(())
    }

    fn cancel(&mut self, completed: &mut Vec<Completion>) {
        for write in self.input.drain(..) {
            completed.push((write.actor, write.request, Err(Failure::Native.into())));
        }
        self.replies.clear();
    }
}
