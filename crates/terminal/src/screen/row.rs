use std::ops::Range;

use crate::{Cell, Style};

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub cells: Vec<Cell>,
    pub wrapped: bool,
}

impl Row {
    pub fn new(columns: u16) -> Self {
        Self {
            cells: vec![Cell::new(); usize::from(columns)],
            wrapped: false,
        }
    }

    pub fn clear(&mut self, style: Style) {
        for cell in &mut self.cells {
            cell.erase(style);
        }
        self.wrapped = false;
    }

    pub fn reset(&mut self) {
        self.cells.fill(Cell::new());
        self.wrapped = false;
    }

    pub fn repair(&mut self, column: u16) {
        let index = usize::from(column);
        let Some(&cell) = self.cells.get(index) else {
            return;
        };
        if cell.width == 2 {
            let next = index + 1;
            let target = if next < self.cells.len() { next } else { index };
            let style = self.cells[target].style;
            self.cells[target].erase(style);
        } else if cell.width == 0 && index > 0 {
            let style = self.cells[index - 1].style;
            self.cells[index - 1].erase(style);
        }
    }

    pub fn erase(&mut self, column: u16, style: Style) {
        let index = usize::from(column);
        if index >= self.cells.len() {
            return;
        }
        let wide = self.cells[index].width == 2;
        self.repair(column);
        self.cells[index].erase(style);
        let limit = (self.cells.len() as u16).saturating_sub(if wide { 2 } else { 1 });
        if column == limit {
            self.wrapped = false;
        }
    }

    pub fn wipe(&mut self, range: Range<u16>, style: Style) -> (u16, u16) {
        if range.start >= range.end {
            return (range.start, range.start);
        }
        let mut left = range.start;
        if left > 0
            && self
                .cells
                .get(usize::from(left))
                .is_some_and(|cell| cell.width == 0)
        {
            left -= 1;
        }
        let mut right = range.end.min(self.cells.len() as u16);
        if right > left
            && usize::from(right) < self.cells.len()
            && self.cells[usize::from(right - 1)].width == 2
        {
            right += 1;
        }
        for column in range {
            self.erase(column, style);
        }
        (left, right)
    }

    pub fn insert(&mut self, column: u16, count: u16) {
        let total = self.cells.len();
        let start = usize::from(column).min(total);
        let amount = usize::from(count).min(total - start);
        if amount == 0 {
            self.wrapped = false;
            return;
        }
        let continuation = self.cells[start].width == 0;
        if continuation {
            self.cells[start].width = 1;
        }
        let slice = &mut self.cells[start..];
        slice.rotate_right(amount);
        slice[..amount].fill(Cell::new());
        if continuation {
            self.cells[start].width = 0;
        }
        self.trim();
    }

    pub fn remove(&mut self, range: Range<u16>) -> u16 {
        self.wrapped = false;
        if range.start >= range.end {
            return range.start;
        }
        let mut left = range.start;
        if left > 0
            && self
                .cells
                .get(usize::from(left))
                .is_some_and(|cell| cell.width == 0)
        {
            left -= 1;
        }
        self.repair(range.start);
        let last = range.end - 1;
        if last != range.start {
            self.repair(last);
        }
        let start = usize::from(range.start);
        let count = usize::from(range.end - range.start);
        let slice = &mut self.cells[start..];
        slice[..count].fill(Cell::new());
        slice.rotate_left(count);
        left
    }

    pub fn resize(&mut self, width: u16) {
        let target = usize::from(width);
        match target.cmp(&self.cells.len()) {
            std::cmp::Ordering::Equal => {}
            std::cmp::Ordering::Less => {
                self.cells.truncate(target);
                self.trim();
            }
            std::cmp::Ordering::Greater => {
                self.cells.resize(target, Cell::new());
                self.wrapped = false;
            }
        }
    }

    pub fn write(&self, output: &mut String, wrapping: bool) {
        let mut skip = false;
        let mut previous = 0u16;
        for (index, cell) in self.cells.iter().enumerate() {
            if std::mem::take(&mut skip) {
                continue;
            }
            skip = cell.width == 2;
            let column = index as u16;
            if !cell.text.is_empty() {
                for _ in 0..(column - previous) {
                    output.push(' ');
                }
                previous = column;
                output.push_str(&cell.text);
                previous += if cell.width == 2 { 2 } else { 1 };
            }
        }
        if previous == 0 && wrapping {
            output.push('\n');
        }
    }

    fn trim(&mut self) {
        self.wrapped = false;
        if let Some(last) = self.cells.last_mut()
            && last.width == 2
        {
            let style = last.style;
            last.erase(style);
        }
    }
}
