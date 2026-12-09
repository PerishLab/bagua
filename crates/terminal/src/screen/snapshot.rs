use std::num::NonZeroU8;
use std::sync::Arc;

use super::buffer::{Buffer, SLOTS};
use crate::{Cell, Cursor, Extent, Failure, History, Modes, Point, Revision};

#[derive(Clone)]
pub struct Snapshot {
    buffer: Arc<Buffer>,
    cursor: Cursor,
    modes: Modes,
    revision: Revision,
    history: History,
    offset: usize,
    rows: Vec<(Vec<Cell>, bool)>,
    column: u16,
    links: Vec<String>,
    map: [Option<NonZeroU8>; SLOTS],
}

#[derive(Clone, Copy)]
pub(crate) struct State {
    pub cursor: Cursor,
    pub modes: Modes,
    pub revision: Revision,
}

impl Snapshot {
    pub(crate) fn new(buffer: Arc<Buffer>, state: State, history: History) -> Self {
        let (links, map) = buffer.catalog();
        Self {
            buffer,
            cursor: state.cursor,
            modes: state.modes,
            revision: state.revision,
            history,
            offset: 0,
            rows: Vec::new(),
            column: 0,
            links,
            map,
        }
    }

    pub fn links(&self) -> Vec<String> {
        if self.offset == 0 {
            self.links.clone()
        } else {
            Vec::new()
        }
    }

    pub fn revision(&self) -> Revision {
        self.revision
    }

    pub fn extent(&self) -> Extent {
        self.buffer.extent
    }

    pub fn contents(&self) -> String {
        if self.offset == 0 {
            return self.buffer.contents();
        }
        let mut text = String::new();
        for (index, (cells, wrapped)) in self.rows.iter().enumerate() {
            let mut row = String::with_capacity(cells.len());
            for cell in cells {
                if cell.text.is_empty() && cell.width != 0 {
                    row.push(' ');
                } else {
                    row.push_str(&cell.text);
                }
            }
            text.push_str(row.trim_end_matches(' '));
            if !wrapped && index + 1 < self.rows.len() {
                text.push('\n');
            }
        }
        text.trim_end_matches('\n').into()
    }

    pub fn cell(&self, position: Point) -> Option<Cell> {
        if self.offset != 0 {
            return self
                .rows
                .get(usize::from(position.y))?
                .0
                .get(usize::from(position.x))
                .copied();
        }
        let mut cell = self.buffer.cell(position.y, position.x)?;
        if let Some(slot) = cell.link {
            cell.link = self.map[usize::from(slot.get())];
        }
        Some(cell)
    }

    pub fn wrapped(&self, row: u16) -> bool {
        if self.offset != 0 {
            return self.rows.get(usize::from(row)).is_some_and(|item| item.1);
        }
        self.buffer.wrapped(row)
    }

    pub fn cursor(&self) -> Cursor {
        let mut cursor = self.cursor;
        if self.offset != 0 {
            cursor.visible = false;
        }
        cursor
    }

    pub fn modes(&self) -> Modes {
        self.modes
    }

    pub fn history(&self) -> usize {
        if self.modes.alternate {
            0
        } else {
            self.history.count()
        }
    }

    pub fn offset(&self) -> usize {
        self.offset
    }

    pub fn view(&self, offset: usize) -> Result<Self, Failure> {
        self.window(offset, 0)
    }

    pub fn window(&self, offset: usize, column: u16) -> Result<Self, Failure> {
        if offset == 0 && column != 0 {
            return Err(Failure::Position);
        }
        if u32::from(column) + u32::from(self.extent().width()) > u32::from(crate::COLUMNS) {
            return Err(Failure::Position);
        }
        if offset > self.history() {
            return Err(Failure::Position);
        }
        let mut view = self.clone();
        view.offset = offset;
        view.column = column;
        view.rows.clear();
        if offset != 0 {
            view.populate()?;
        }
        Ok(view)
    }

    fn populate(&mut self) -> Result<(), Failure> {
        let width = self.extent().width();
        let height = usize::from(self.extent().height());
        let count = self.offset.min(height);
        let first = self.history.range().next - self.offset as u64;
        for start in (0..count).step_by(crate::PAGE) {
            for line in self
                .history
                .page(first + start as u64, (count - start).min(crate::PAGE))?
            {
                self.rows
                    .push((edges(line.slice(self.column, width)), line.wrapped));
            }
        }
        for y in 0..(height - count) as u16 {
            let cells = (0..width)
                .map(|x| {
                    let mut cell = self.buffer.cell(y, x + self.column).unwrap_or_default();
                    cell.link = None;
                    cell
                })
                .collect();
            self.rows.push((edges(cells), self.buffer.wrapped(y)));
        }
        Ok(())
    }
}

fn edges(mut cells: Vec<Cell>) -> Vec<Cell> {
    if let Some(cell) = cells.first_mut()
        && cell.width == 0
    {
        cell.text.clear();
        cell.width = 1;
    }
    if let Some(cell) = cells.last_mut()
        && cell.width == 2
    {
        cell.text.clear();
        cell.width = 1;
    }
    cells
}
