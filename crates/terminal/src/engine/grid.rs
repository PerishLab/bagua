use std::num::NonZeroU8;
use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::screen::{buffer::Buffer, row::Row};
use crate::{Extent, History, Line, Point, Style};

#[derive(Clone, Copy, Default)]
pub(crate) struct Saved {
    pub cursor: Point,
    pub origin: bool,
    pub style: Style,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Stamp {
    pub style: Style,
    pub link: Option<NonZeroU8>,
}

pub(crate) struct Grid {
    pub buffer: Arc<Buffer>,
    pub dirty: Vec<Option<(u16, u16)>>,
    pub cursor: Point,
    pub saved: Saved,
    pub link: Option<NonZeroU8>,
    pub top: u16,
    pub bottom: u16,
    pub origin: bool,
    pub past: usize,
    pub primary: bool,
}

impl Grid {
    pub fn new(extent: Extent, primary: bool) -> Self {
        Self {
            buffer: Arc::new(Buffer::new(extent)),
            dirty: vec![None; usize::from(extent.height())],
            cursor: Point::default(),
            saved: Saved::default(),
            link: None,
            top: 0,
            bottom: extent.height() - 1,
            origin: false,
            past: 0,
            primary,
        }
    }

    pub fn width(&self) -> u16 {
        self.buffer.extent.width()
    }

    pub fn height(&self) -> u16 {
        self.buffer.extent.height()
    }

    pub fn clear(&mut self) {
        let height = self.height();
        let width = self.width();
        self.cursor = Point::default();
        self.saved = Saved::default();
        self.link = None;
        self.top = 0;
        self.bottom = height - 1;
        self.origin = false;
        self.past = 0;
        let buffer = Arc::make_mut(&mut self.buffer);
        buffer.links.clear();
        for row in &mut buffer.rows {
            row.reset();
        }
        self.dirty.fill(Some((0, width)));
    }

    pub fn save(&mut self, style: Style) {
        self.saved = Saved {
            cursor: self.cursor,
            origin: self.origin,
            style,
        };
    }

    pub fn restore(&mut self) -> Style {
        self.cursor = self.saved.cursor;
        self.origin = self.saved.origin;
        self.saved.style
    }

    pub fn settle(&mut self) {
        self.dirty.fill(None);
    }

    pub fn locate(&mut self, mut target: Point) {
        if self.origin {
            target.y = target.y.saturating_add(self.top);
        }
        let top = if self.origin { self.top } else { 0 };
        let bottom = if self.origin {
            self.bottom
        } else {
            self.height() - 1
        };
        self.cursor.y = target.y.clamp(top, bottom);
        self.cursor.x = target.x.min(self.width() - 1);
    }

    pub fn region(&mut self, top: u16, bottom: u16) {
        let limit = self.height() - 1;
        let clamped = bottom.min(limit);
        if top < clamped {
            self.top = top;
            self.bottom = clamped;
        } else {
            self.top = 0;
            self.bottom = limit;
        }
        self.cursor = Point { x: 0, y: self.top };
    }

    pub fn home(&mut self, origin: bool) {
        self.origin = origin;
        self.locate(Point::default());
    }

    pub fn up(&mut self, count: u16, history: &mut History) {
        let capture = self.primary && self.top == 0;
        let width = self.width();
        let start = usize::from(self.top);
        let end = usize::from(self.bottom);
        let buffer = Arc::make_mut(&mut self.buffer);
        let slice = &mut buffer.rows[start..=end];
        let moved = usize::from(count).min(slice.len());
        if moved == 0 {
            return;
        }
        if capture {
            self.past = self.past.saturating_add(moved);
        }
        for row in &mut slice[..moved] {
            if capture {
                history.push(Line::capture(&row.cells, width, row.wrapped));
            }
            row.reset();
        }
        slice.rotate_left(moved);
        self.soil(self.top..=self.bottom);
    }

    pub fn down(&mut self, count: u16) {
        if count == 0 {
            return;
        }
        let start = usize::from(self.top);
        let end = usize::from(self.bottom);
        let buffer = Arc::make_mut(&mut self.buffer);
        let slice = &mut buffer.rows[start..=end];
        let moved = usize::from(count).min(slice.len());
        slice.rotate_right(moved);
        for row in &mut slice[..moved] {
            row.reset();
        }
        buffer.rows[end].wrapped = false;
        self.soil(self.top..=self.bottom);
    }

    pub fn advance(&mut self, lines: u16, history: &mut History) -> u16 {
        let inside = self.inside();
        self.cursor.y = self.cursor.y.saturating_add(lines);
        let limit = if inside {
            self.bottom
        } else {
            self.height() - 1
        };
        let overflow = if self.cursor.y > limit {
            let extra = self.cursor.y - limit;
            self.cursor.y = limit;
            extra
        } else {
            0
        };
        if inside && overflow > 0 {
            self.up(overflow, history);
            overflow
        } else {
            0
        }
    }

    pub fn reverse(&mut self, lines: u16) {
        let inside = self.inside();
        let extra = lines.saturating_sub(self.cursor.y);
        self.cursor.y = self.cursor.y.saturating_sub(lines);
        let underflow = if inside && self.cursor.y < self.top {
            let delta = self.top - self.cursor.y;
            self.cursor.y = self.top;
            delta
        } else {
            0
        };
        self.down(underflow + extra);
    }

    pub fn resize(&mut self, extent: Extent) {
        let old = self.buffer.extent;
        if extent == old {
            return;
        }
        self.top = 0;
        self.bottom = old.height() - 1;
        let delta = old.height().abs_diff(extent.height());
        let buffer = Arc::make_mut(&mut self.buffer);
        let shift = if extent.height() < old.height() {
            let excess = old.height() - self.cursor.y - 1;
            let pushed = delta.saturating_sub(excess);
            let moved = usize::from(pushed).min(buffer.rows.len());
            if self.primary {
                self.past = self.past.saturating_add(moved);
            }
            for row in &mut buffer.rows[..moved] {
                row.reset();
            }
            buffer.rows.rotate_left(moved);
            buffer.rows.truncate(usize::from(extent.height()));
            pushed
        } else if self.primary {
            let pulled = u16::try_from(self.past).unwrap_or(u16::MAX).min(delta);
            let blanks = (0..pulled).map(|_| Row::new(extent.width()));
            buffer.rows.splice(0..0, blanks);
            buffer
                .rows
                .resize_with(usize::from(extent.height()), || Row::new(extent.width()));
            self.past -= usize::from(pulled);
            pulled
        } else {
            buffer
                .rows
                .resize_with(usize::from(extent.height()), || Row::new(extent.width()));
            0
        };
        if let Some(last) = buffer.rows.last_mut() {
            last.wrapped = false;
        }
        for row in &mut buffer.rows {
            row.resize(extent.width());
        }
        if extent.height() < old.height() {
            self.cursor.y = self.cursor.y.saturating_sub(shift);
            self.saved.cursor.y = self
                .saved
                .cursor
                .y
                .saturating_sub(shift)
                .min(extent.height() - 1);
        } else {
            self.cursor.y += shift;
            self.saved.cursor.y = (self.saved.cursor.y + shift).min(extent.height() - 1);
        }
        self.cursor.x = self.cursor.x.min(extent.width() - 1);
        self.saved.cursor.x = self.saved.cursor.x.min(extent.width() - 1);
        self.bottom = extent.height() - 1;
        buffer.extent = extent;
        self.dirty = vec![Some((0, extent.width())); usize::from(extent.height())];
    }

    pub fn inside(&self) -> bool {
        (self.top..=self.bottom).contains(&self.cursor.y)
    }

    pub fn touch(&mut self, row: u16, start: u16, end: u16) {
        let limit = self.width();
        let end = end.min(limit);
        let start = start.min(end);
        if start >= end {
            return;
        }
        if let Some(slot) = self.dirty.get_mut(usize::from(row)) {
            *slot = match *slot {
                Some((low, high)) => Some((low.min(start), high.max(end))),
                None => Some((start, end)),
            };
        }
    }

    pub fn soil(&mut self, rows: RangeInclusive<u16>) {
        let width = self.width();
        for row in rows {
            if let Some(slot) = self.dirty.get_mut(usize::from(row)) {
                *slot = Some((0, width));
            }
        }
    }
}
