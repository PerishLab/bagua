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
}

#[cfg(test)]
mod tests {
    use super::{Pane, Source};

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
}
