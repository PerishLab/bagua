use super::{Completion, Failure, Pane, Transfer};
use crate::host::pane::Source;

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
                completed.push((write.actor, write.request, Err(error)));
            }
        }
    }

    pub(super) fn respond(&mut self, metrics: &mut protocol::wire::Pty) {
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
                self.fault = Some(match other {
                    Err(error) => error,
                    _ => Failure::Native.into(),
                });
                self.reported = false;
                self.replies.clear();
            }
        }
    }
}
