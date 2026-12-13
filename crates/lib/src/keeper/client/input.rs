use super::{Client, Fault, Transfer, native};

pub(super) struct Input {
    receipt: bool,
    outstanding: usize,
    confirmed: usize,
}

impl Input {
    pub(super) fn new(receipt: bool) -> Self {
        Self {
            receipt,
            outstanding: 0,
            confirmed: 0,
        }
    }

    pub(super) fn confirm(&mut self, count: usize) -> bool {
        if !self.receipt || count == 0 || count > self.outstanding - self.confirmed {
            return false;
        }
        self.confirmed += count;
        true
    }
}

impl Client {
    pub(crate) fn receipt(&self) -> bool {
        self.input.receipt
    }

    pub fn confirmed(&self) -> bool {
        self.input.confirmed > 0
    }

    pub fn writable(&self) -> bool {
        let idle = self.pipe.idle() && (!self.input.receipt || self.input.outstanding == 0);
        self.confirmed() || self.stopped() || idle
    }

    fn stopped(&self) -> bool {
        let done = self.retiring || self.eof || self.exit.is_some();
        done || self.pipe.closed() || self.fault.is_some()
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<Transfer, Fault> {
        if self.input.outstanding != 0 && !self.confirmed() {
            self.poll();
        }
        if self.confirmed() {
            let count = std::mem::take(&mut self.input.confirmed);
            self.input.outstanding -= count;
            return Ok(Transfer::Bytes(count));
        }
        if self.stopped() {
            return Err(self
                .fault
                .clone()
                .unwrap_or_else(|| protocol::Failure::Native.into()));
        }
        if self.input.outstanding == 0 {
            let bytes = &bytes[..bytes.len().min(pty::CHUNK)];
            if bytes.is_empty() {
                return Ok(Transfer::Bytes(0));
            }
            self.pipe
                .input(bytes, self.binary, self.input.receipt)
                .map_err(native)?;
            self.input.outstanding = bytes.len();
            if !self.pipe.flush().map_err(native)? {
                return Ok(Transfer::Eof);
            }
        }
        if !self.input.receipt && self.pipe.idle() {
            return Ok(Transfer::Bytes(std::mem::take(&mut self.input.outstanding)));
        }
        Ok(Transfer::Pending)
    }
}
