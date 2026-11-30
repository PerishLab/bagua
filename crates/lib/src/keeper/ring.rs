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

    pub fn chunks(&self) -> impl Iterator<Item = &[u8]> {
        let (first, second) = self.bytes.as_slices();
        first.chunks(pty::CHUNK).chain(second.chunks(pty::CHUNK))
    }
}

#[cfg(test)]
mod tests {
    use super::{CAPACITY, Ring};
    use protocol::wire::{encode, keeper};

    #[test]
    fn replay() {
        let mut ring = Ring::default();
        ring.push(&vec![199; CAPACITY - 7]);
        ring.push(&[255; 29]);
        let mut replayed = 0;
        for bytes in ring.chunks() {
            encode(&keeper::Event::Output(bytes.to_vec()), keeper::LIMIT).unwrap();
            for &byte in bytes {
                assert_eq!(byte, if replayed < CAPACITY - 29 { 199 } else { 255 });
                replayed += 1;
            }
        }
        assert_eq!(replayed, CAPACITY);
    }
}
