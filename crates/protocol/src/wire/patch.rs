use crate::Failure;
use serde::{Deserialize, Serialize};
use terminal::{Cell, Cursor, Extent, Modes, Revision};

use super::Screen;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub row: u16,
    pub start: u16,
    pub cells: Vec<Cell>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    pub bytes: u64,
    pub unsupported: u64,
    pub bells: u64,
    pub base: Revision,
    pub revision: Revision,
    pub extent: Extent,
    pub cursor: Cursor,
    pub modes: Modes,
    pub wrapped: Vec<bool>,
    pub rows: Vec<Span>,
}

impl Patch {
    pub fn apply(&self, current: &Screen) -> Result<Screen, Failure> {
        if self.revision <= self.base {
            return Err(Failure::Payload);
        }
        if current.revision != self.base || current.extent != self.extent {
            return Err(Failure::Baseline);
        }
        let width = usize::from(self.extent.width());
        let height = usize::from(self.extent.height());
        let total = width.checked_mul(height).ok_or(Failure::Payload)?;
        if self.wrapped.len() != height || current.cells.len() != total {
            return Err(Failure::Payload);
        }
        let mut cells = current.cells.clone();
        for span in &self.rows {
            let row = usize::from(span.row);
            let start = usize::from(span.start);
            let end = start
                .checked_add(span.cells.len())
                .ok_or(Failure::Payload)?;
            if row >= height || end > width {
                return Err(Failure::Payload);
            }
            let offset = row * width + start;
            cells[offset..offset + span.cells.len()].copy_from_slice(&span.cells);
        }
        Ok(Screen {
            bytes: self.bytes,
            unsupported: self.unsupported,
            bells: self.bells,
            revision: self.revision,
            extent: self.extent,
            cursor: self.cursor,
            modes: self.modes,
            cells,
            wrapped: self.wrapped.clone(),
            links: current.links.clone(),
        })
    }

    pub fn update(&self, current: &mut Screen) -> Result<(), Failure> {
        if self.revision <= self.base {
            return Err(Failure::Payload);
        }
        if current.revision != self.base || current.extent != self.extent {
            return Err(Failure::Baseline);
        }
        let width = usize::from(self.extent.width());
        let height = usize::from(self.extent.height());
        let total = width.checked_mul(height).ok_or(Failure::Payload)?;
        if self.wrapped.len() != height || current.cells.len() != total {
            return Err(Failure::Payload);
        }
        for span in &self.rows {
            let row = usize::from(span.row);
            let start = usize::from(span.start);
            let end = start
                .checked_add(span.cells.len())
                .ok_or(Failure::Payload)?;
            if row >= height || end > width {
                return Err(Failure::Payload);
            }
        }
        for span in &self.rows {
            let offset = usize::from(span.row) * width + usize::from(span.start);
            current.cells[offset..offset + span.cells.len()].copy_from_slice(&span.cells);
        }
        current.bytes = self.bytes;
        current.unsupported = self.unsupported;
        current.bells = self.bells;
        current.revision = self.revision;
        current.cursor = self.cursor;
        current.modes = self.modes;
        current.wrapped.clone_from(&self.wrapped);
        Ok(())
    }
}
