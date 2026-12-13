use protocol::wire::keeper;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Input {
    queue: VecDeque<Entry>,
    size: usize,
}

struct Entry {
    bytes: Vec<u8>,
    offset: usize,
    receipt: bool,
}

impl Input {
    pub fn full(&self) -> bool {
        self.size >= keeper::LIMIT || self.queue.len() >= 1024
    }

    pub fn push(&mut self, bytes: Vec<u8>, receipt: bool) {
        if bytes.is_empty() {
            return;
        }
        self.size += bytes.len();
        self.queue.push_back(Entry {
            bytes,
            offset: 0,
            receipt,
        });
    }

    pub fn front(&self, congested: bool) -> Option<&[u8]> {
        let entry = self.queue.front()?;
        (!entry.receipt || !congested).then_some(&entry.bytes[entry.offset..])
    }

    pub fn complete(&mut self, count: usize) -> Option<keeper::Event> {
        let entry = self.queue.front_mut()?;
        entry.offset += count;
        let receipt = entry.receipt;
        if entry.offset == entry.bytes.len() {
            self.size -= entry.bytes.len();
            self.queue.pop_front();
        }
        receipt.then_some(keeper::Event::Written(count as u32))
    }

    pub fn receipts(&self) -> bool {
        self.queue.iter().any(|entry| entry.receipt)
    }

    pub fn detach(&mut self) {
        for entry in &mut self.queue {
            entry.receipt = false;
        }
    }
}

#[cfg(test)]
mod tests;
