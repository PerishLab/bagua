use std::collections::VecDeque;

pub const CAPACITY: usize = 1_048_576;

#[derive(Default)]
pub(super) struct Ring {
    bytes: VecDeque<u8>,
}

impl Ring {
    pub fn push(&mut self, chunk: &[u8]) {
        if chunk.len() >= CAPACITY {
            self.bytes.clear();
            let start = chunk.len() - CAPACITY;
            self.bytes.extend(&chunk[start..]);
            return;
        }
        let excess = self
            .bytes
            .len()
            .saturating_add(chunk.len())
            .saturating_sub(CAPACITY);
        if excess > 0 {
            self.bytes.drain(..excess);
        }
        self.bytes.extend(chunk);
    }

    pub fn snapshot(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes.len());
        let (first, second) = self.bytes.as_slices();
        out.extend_from_slice(first);
        out.extend_from_slice(second);
        out
    }

    pub fn empty(&self) -> bool {
        self.bytes.is_empty()
    }
}
