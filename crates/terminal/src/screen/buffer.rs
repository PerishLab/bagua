use std::num::NonZeroU8;
use std::sync::Arc;

use super::row::Row;
use crate::{Cell, Extent, LINKS};

pub(crate) const SLOTS: usize = LINKS + 1;

#[derive(Clone)]
pub(crate) struct Buffer {
    pub rows: Vec<Row>,
    pub extent: Extent,
    pub links: Vec<Arc<str>>,
}

impl Buffer {
    pub fn new(extent: Extent) -> Self {
        Self {
            rows: vec![Row::new(extent.width()); usize::from(extent.height())],
            extent,
            links: Vec::new(),
        }
    }

    pub fn cell(&self, y: u16, x: u16) -> Option<Cell> {
        self.rows
            .get(usize::from(y))?
            .cells
            .get(usize::from(x))
            .copied()
    }

    pub fn wrapped(&self, y: u16) -> bool {
        self.rows.get(usize::from(y)).is_some_and(|row| row.wrapped)
    }

    pub fn contents(&self) -> String {
        let mut output = String::new();
        let mut wrapping = false;
        for row in &self.rows {
            row.write(&mut output, wrapping);
            if !row.wrapped {
                output.push('\n');
            }
            wrapping = row.wrapped;
        }
        while output.ends_with('\n') {
            output.pop();
        }
        output
    }

    pub fn admit(&mut self, uri: &Arc<str>) -> Option<NonZeroU8> {
        if let Some(index) = self.links.iter().position(|item| item == uri) {
            return NonZeroU8::new((index + 1) as u8);
        }
        if self.links.len() >= LINKS {
            self.compact();
        }
        if self.links.len() < LINKS {
            self.links.push(uri.clone());
            NonZeroU8::new(self.links.len() as u8)
        } else {
            None
        }
    }

    pub fn catalog(&self) -> (Vec<String>, [Option<NonZeroU8>; SLOTS]) {
        if self.links.is_empty() {
            return (Vec::new(), [None; SLOTS]);
        }
        let mut links = Vec::new();
        let mut map = [None; SLOTS];
        for slot in self
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .filter_map(|cell| cell.link)
        {
            let raw = usize::from(slot.get());
            if raw == 0 || raw >= SLOTS || map[raw].is_some() {
                continue;
            }
            if let Some(uri) = self.links.get(raw - 1)
                && links.len() < LINKS
            {
                links.push(uri.to_string());
                map[raw] = NonZeroU8::new(links.len() as u8);
            }
        }
        (links, map)
    }

    fn compact(&mut self) {
        let mut used = 0u64;
        for slot in self
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .filter_map(|cell| cell.link)
        {
            let shift = slot.get().saturating_sub(1);
            if usize::from(shift) < LINKS {
                used |= 1u64 << shift;
            }
        }
        if used == 0 {
            self.links.clear();
            return;
        }
        let previous = std::mem::take(&mut self.links);
        let mut remap = [None; SLOTS];
        for (index, uri) in previous.into_iter().enumerate() {
            if (used >> index) & 1 != 0 {
                self.links.push(uri);
                remap[index + 1] = NonZeroU8::new(self.links.len() as u8);
            }
        }
        for cell in self.rows.iter_mut().flat_map(|row| &mut row.cells) {
            if let Some(slot) = cell.link {
                cell.link = remap[usize::from(slot.get())];
            }
        }
    }
}
