use std::sync::Arc;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::grid::{Grid, Stamp};
use crate::screen::row::Row;
use crate::{Cell, History, Point, Style, Text};

impl Grid {
    pub fn ascii(&mut self, slice: &[u8], stamp: Stamp, history: &mut History) -> Option<char> {
        let mut remaining = slice;
        while !remaining.is_empty() {
            let columns = self.width();
            if self.cursor.x >= columns {
                self.wrap(1, history);
            }
            let x = usize::from(self.cursor.x);
            let y = self.cursor.y;
            let take = usize::from(columns - self.cursor.x).min(remaining.len());
            let mut left = self.cursor.x;
            let mut right = self.cursor.x + take as u16;
            let buffer = Arc::make_mut(&mut self.buffer);
            let row = &mut buffer.rows[usize::from(y)];
            if x > 0 && row.cells[x - 1].width == 2 {
                let prior = row.cells[x - 1].style;
                row.cells[x - 1].erase(prior);
                left -= 1;
            }
            let trailing = row.cells[x + take - 1].width == 2;
            for (slot, &byte) in row.cells[x..x + take].iter_mut().zip(&remaining[..take]) {
                *slot = Cell {
                    text: Text::ascii(byte),
                    width: 1,
                    style: stamp.style,
                    link: stamp.link,
                };
            }
            if trailing && x + take < row.cells.len() {
                row.cells[x + take] = Cell {
                    text: Text::ascii(b' '),
                    width: 1,
                    style: stamp.style,
                    link: None,
                };
                right += 1;
            }
            self.touch(y, left, right);
            self.cursor.x += take as u16;
            remaining = &remaining[take..];
        }
        slice.last().map(|&byte| byte as char)
    }

    pub fn glyph(&mut self, value: char, stamp: Stamp, history: &mut History) -> Option<char> {
        let columns = self.width();
        let raw = UnicodeWidthChar::width(value);
        if raw.is_none() && u32::from(value) < 256 {
            return None;
        }
        let width = raw.unwrap_or(1).min(2) as u16;
        if width > columns {
            return None;
        }
        if width == 0 {
            self.combine(value, stamp, history);
            return None;
        }
        self.wrap(width, history);
        let base = self.cursor;
        let buffer = Arc::make_mut(&mut self.buffer);
        let row = &mut buffer.rows[usize::from(base.y)];
        let index = usize::from(base.x);
        let prior = row.cells[index].width == 2;
        row.cells[index] = Cell {
            text: Text::from(value),
            width: width as u8,
            style: stamp.style,
            link: stamp.link,
        };
        let (left, right) = cleanup(row, base.x, prior, stamp);
        self.touch(base.y, left, right);
        self.cursor.x = self.cursor.x.saturating_add(width);
        Some(value)
    }

    fn wrap(&mut self, width: u16, history: &mut History) {
        let columns = self.width();
        if self.cursor.x <= columns - width {
            return;
        }
        let last = &self.buffer.rows[usize::from(self.cursor.y)].cells[usize::from(columns - 1)];
        let flag = !last.text.is_empty() || last.width == 0;
        let mut previous = self.cursor.y;
        self.cursor.x = 0;
        let scrolled = self.advance(1, history);
        if previous == 0 && scrolled > 0 {
            return;
        }
        previous -= scrolled;
        let next = self.cursor.y;
        let wrapped = flag && previous + 1 == next;
        Arc::make_mut(&mut self.buffer).rows[usize::from(previous)].wrapped = wrapped;
    }

    fn combine(&mut self, value: char, stamp: Stamp, history: &mut History) {
        if self.cursor.x == 0 {
            return;
        }
        let mut col = self.cursor.x - 1;
        let y = self.cursor.y;
        if self.buffer.rows[usize::from(y)].cells[usize::from(col)].width == 0 && col > 0 {
            col -= 1;
        }
        let buffer = Arc::make_mut(&mut self.buffer);
        let cell = &mut buffer.rows[usize::from(y)].cells[usize::from(col)];
        let prior = cell.width == 2;
        let link = cell.link;
        if cell.text.len() >= 18 {
            return;
        }
        if cell.text.is_empty() {
            cell.text = Text::ascii(b' ');
        }
        if !cell.text.push(value) {
            return;
        }
        if value == '\u{FE0F}' && UnicodeWidthStr::width(cell.text.view()) > 1 {
            cell.width = 2;
        }
        let wide = cell.width == 2;
        if !prior && wide {
            self.widen(Point { x: col, y }, stamp, history);
            return;
        }
        let (left, right) = cleanup(
            &mut buffer.rows[usize::from(y)],
            col,
            prior,
            Stamp {
                style: stamp.style,
                link,
            },
        );
        self.touch(y, left, right);
    }

    fn widen(&mut self, origin: Point, stamp: Stamp, history: &mut History) {
        let columns = self.width();
        if self.cursor.x >= columns {
            let moved = {
                let row = &mut Arc::make_mut(&mut self.buffer).rows[usize::from(origin.y)];
                let cell = row.cells[usize::from(origin.x)];
                row.cells[usize::from(origin.x)].erase(stamp.style);
                cell
            };
            let mut previous = origin.y;
            self.cursor.x = 0;
            let scrolled = self.advance(1, history);
            if !(previous == 0 && scrolled > 0) {
                previous = previous.saturating_sub(scrolled);
                Arc::make_mut(&mut self.buffer).rows[usize::from(previous)].wrapped = false;
                self.touch(previous, origin.x, columns);
            }
            let target = self.cursor;
            let buffer = Arc::make_mut(&mut self.buffer);
            let prior = buffer.rows[usize::from(target.y)].cells[0].width == 2;
            buffer.rows[usize::from(target.y)].cells[0] = moved;
            let (_, right) = cleanup(
                &mut buffer.rows[usize::from(target.y)],
                0,
                prior,
                Stamp {
                    style: stamp.style,
                    link: moved.link,
                },
            );
            self.touch(target.y, 0, right);
            self.cursor.x = 2;
        } else {
            self.cursor.x = self.cursor.x.saturating_add(1);
            let buffer = Arc::make_mut(&mut self.buffer);
            let link = buffer.rows[usize::from(origin.y)].cells[usize::from(origin.x)].link;
            let (left, right) = cleanup(
                &mut buffer.rows[usize::from(origin.y)],
                origin.x,
                false,
                Stamp {
                    style: stamp.style,
                    link,
                },
            );
            self.touch(origin.y, left, right);
        }
    }
}

fn cleanup(row: &mut Row, column: u16, prior: bool, stamp: Stamp) -> (u16, u16) {
    let index = usize::from(column);
    let wide = row.cells[index].width == 2;
    let mut left = column;
    let mut right = column + if wide { 2 } else { 1 };
    if index > 0 && row.cells[index - 1].width == 2 {
        let saved = row.cells[index - 1].style;
        row.cells[index - 1].erase(saved);
        left -= 1;
    }
    if prior && !wide && index + 1 < row.cells.len() {
        row.cells[index + 1] = Cell {
            text: Text::ascii(b' '),
            width: 1,
            style: stamp.style,
            link: None,
        };
        right = right.max(column + 2);
    }
    if wide && index + 1 < row.cells.len() {
        let displaced = row.cells[index + 1].width == 2;
        row.cells[index + 1] = Cell {
            text: Text::new(),
            width: 0,
            style: Style::new(),
            link: stamp.link,
        };
        if displaced && index + 2 < row.cells.len() {
            row.cells[index + 2].erase(stamp.style);
            right = right.max(column + 3);
            if index + 2 == row.cells.len() - 1 {
                row.wrapped = false;
            }
        }
    }
    (left, right)
}
