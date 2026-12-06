use super::Table;
use crate::{Extent, LINKS, Point};
use std::{num::NonZeroU8, sync::Arc};

#[derive(Clone)]
struct Entry {
    uri: Arc<str>,
    text: Box<str>,
}

pub(super) struct Sheet {
    rows: Vec<Vec<Option<Entry>>>,
    order: Vec<Arc<str>>,
    pub past: usize,
    pub top: u16,
    pub bottom: u16,
}

impl Sheet {
    pub fn new(extent: Extent) -> Self {
        Self {
            rows: vec![vec![None; usize::from(extent.width())]; usize::from(extent.height())],
            order: Vec::new(),
            past: 0,
            top: 0,
            bottom: extent.height() - 1,
        }
    }

    pub fn clear(&mut self) {
        self.wipe();
        self.order.clear();
        self.past = 0;
        self.top = 0;
        self.bottom = (self.rows.len() as u16).saturating_sub(1);
    }

    pub fn wipe(&mut self) {
        for row in &mut self.rows {
            row.fill(None);
        }
    }

    pub fn up(&mut self, count: u16) {
        let start = usize::from(self.top);
        let end = usize::from(self.bottom).min(self.rows.len().saturating_sub(1));
        if start > end {
            return;
        }
        let slice = &mut self.rows[start..=end];
        let moved = usize::from(count).min(slice.len());
        if start == 0 {
            self.past = self.past.saturating_add(moved);
        }
        for row in &mut slice[..moved] {
            row.fill(None);
        }
        slice.rotate_left(moved);
    }

    pub fn down(&mut self, count: u16) {
        let start = usize::from(self.top);
        let end = usize::from(self.bottom).min(self.rows.len().saturating_sub(1));
        if start > end || count == 0 {
            return;
        }
        let slice = &mut self.rows[start..=end];
        let moved = usize::from(count).min(slice.len());
        slice.rotate_right(moved);
        for row in &mut slice[..moved] {
            row.fill(None);
        }
    }

    pub fn insert(&mut self, row: u16, count: u16) {
        if count == 0 || !(self.top..=self.bottom).contains(&row) {
            return;
        }
        let end = usize::from(self.bottom).min(self.rows.len().saturating_sub(1));
        let slice = &mut self.rows[usize::from(row)..=end];
        let moved = usize::from(count).min(slice.len());
        slice.rotate_right(moved);
        for line in &mut slice[..moved] {
            line.fill(None);
        }
    }

    pub fn delete(&mut self, row: u16, count: u16) {
        if !(self.top..=self.bottom).contains(&row) {
            return;
        }
        let end = usize::from(self.bottom).min(self.rows.len().saturating_sub(1));
        let slice = &mut self.rows[usize::from(row)..=end];
        let moved = usize::from(count).min(slice.len());
        for line in &mut slice[..moved] {
            line.fill(None);
        }
        slice.rotate_left(moved);
    }

    pub fn shift(&mut self, point: Point, count: u16, insert: bool) {
        let Some(row) = self.rows.get_mut(usize::from(point.y)) else {
            return;
        };
        let width = row.len();
        let col = usize::from(point.x).min(width);
        let amount = usize::from(count).min(width - col);
        if amount == 0 {
            return;
        }
        if insert {
            row[col..].rotate_right(amount);
            row[col..col + amount].fill(None);
        } else {
            row.drain(col..col + amount);
            row.resize(width, None);
        }
    }

    pub fn blank(&mut self, row: u16, range: std::ops::Range<u16>) {
        if let Some(cells) = self.rows.get_mut(usize::from(row)) {
            let start = usize::from(range.start).min(cells.len());
            let end = usize::from(range.end).min(cells.len());
            if start < end {
                cells[start..end].fill(None);
            }
        }
    }

    pub fn region(&mut self, top: u16, bottom: u16) {
        let limit = (self.rows.len() as u16).saturating_sub(1);
        let top = top.saturating_sub(1);
        let bottom = bottom.saturating_sub(1).min(limit);
        if top < bottom {
            self.top = top;
            self.bottom = bottom;
        } else {
            self.top = 0;
            self.bottom = limit;
        }
    }

    pub fn admit(&mut self, uri: &Arc<str>, screen: &vt100::Screen) -> Option<Arc<str>> {
        if let Some(found) = self.order.iter().find(|item| **item == *uri) {
            return Some(found.clone());
        }
        if self.order.len() >= LINKS {
            self.compact(screen);
        }
        if self.order.len() < LINKS {
            self.order.push(uri.clone());
            Some(uri.clone())
        } else {
            None
        }
    }

    pub fn assign(&mut self, point: Point, uri: Option<Arc<str>>, text: &str) {
        if let Some(slot) = self
            .rows
            .get_mut(usize::from(point.y))
            .and_then(|row| row.get_mut(usize::from(point.x)))
        {
            *slot = uri.map(|uri| Entry {
                uri,
                text: text.into(),
            });
        }
    }

    pub fn refresh(&mut self, point: Point, text: &str) {
        if let Some(Some(entry)) = self
            .rows
            .get_mut(usize::from(point.y))
            .and_then(|row| row.get_mut(usize::from(point.x)))
        {
            entry.text = text.into();
        }
    }

    pub fn resize(&mut self, cursor: u16, extent: Extent, primary: bool) -> u16 {
        let old = self.rows.len() as u16;
        let height = extent.height();
        let width = usize::from(extent.width());
        let mut cursor = cursor;
        if height < old {
            let drop = old - height;
            let tail = old.saturating_sub(1).saturating_sub(cursor).min(drop);
            self.rows.truncate(usize::from(old - tail));
            let head = usize::from(drop - tail).min(self.rows.len());
            self.rows.drain(..head);
            self.past = self.past.saturating_add(head);
            cursor = cursor.saturating_sub(head as u16);
        } else if height > old {
            let pulled = if primary {
                self.past.min(usize::from(height - old))
            } else {
                0
            };
            self.rows
                .splice(..0, (0..pulled).map(|_| vec![None; width]));
            self.past -= pulled;
            cursor += pulled as u16;
            self.rows
                .resize_with(usize::from(height), || vec![None; width]);
        }
        for row in &mut self.rows {
            row.resize(width, None);
        }
        self.top = 0;
        self.bottom = height - 1;
        cursor
    }

    pub fn table(&self, screen: &vt100::Screen) -> Table {
        let (height, width) = screen.size();
        let mut links = Vec::new();
        let mut slots = vec![None; usize::from(height.get()) * usize::from(width.get())];
        for y in 0..height.get() {
            for x in 0..width.get() {
                if !self.matches(screen, y, x) {
                    continue;
                }
                let uri = &self.rows[usize::from(y)][usize::from(x)]
                    .as_ref()
                    .unwrap()
                    .uri;
                let index = match links.iter().position(|item: &String| item == uri.as_ref()) {
                    Some(found) => found,
                    None if links.len() < LINKS => {
                        links.push(uri.to_string());
                        links.len() - 1
                    }
                    None => continue,
                };
                let offset = usize::from(y) * usize::from(width.get()) + usize::from(x);
                slots[offset] = NonZeroU8::new((index + 1) as u8);
            }
        }
        Table {
            links,
            slots,
            width: width.get(),
        }
    }

    fn matches(&self, screen: &vt100::Screen, y: u16, x: u16) -> bool {
        let Some(entry) = self
            .rows
            .get(usize::from(y))
            .and_then(|row| row.get(usize::from(x)))
            .and_then(Option::as_ref)
        else {
            return false;
        };
        let Some(cell) = screen.cell(y, x) else {
            return false;
        };
        if cell.is_wide_continuation() {
            x > 0
                && self.matches(screen, y, x - 1)
                && self.rows[usize::from(y)][usize::from(x - 1)]
                    .as_ref()
                    .is_some_and(|lead| lead.uri == entry.uri)
        } else {
            cell.contents() == entry.text.as_ref()
        }
    }

    fn compact(&mut self, screen: &vt100::Screen) {
        for y in 0..self.rows.len() as u16 {
            let width = self.rows[usize::from(y)].len() as u16;
            for x in 0..width {
                if !self.matches(screen, y, x) {
                    self.rows[usize::from(y)][usize::from(x)] = None;
                }
            }
        }
        self.order.retain(|candidate| {
            self.rows
                .iter()
                .flatten()
                .flatten()
                .any(|entry| entry.uri == *candidate)
        });
    }
}
