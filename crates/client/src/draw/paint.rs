use protocol::Failure;
use std::{fmt::Write, sync::Arc};
use terminal::{Extent, Point, Tracking};

#[derive(Clone)]
pub struct Paint {
    pub(crate) tracking: Tracking,
    pub(crate) rows: Vec<Arc<str>>,
    pub(crate) cursor: Option<Point>,
    pub(crate) extent: Extent,
}

impl Paint {
    pub(crate) fn check(&self) -> Result<(), Failure> {
        if self.rows.iter().map(|row| row.len() + 16).sum::<usize>() + 128 > 4_194_304 {
            return Err(Failure::Capacity);
        }
        Ok(())
    }

    pub(crate) fn render(&self, previous: Option<&Self>) -> Vec<u8> {
        let initial = previous.is_none();
        let visible = previous.is_some_and(|old| old.cursor.is_some());
        let previous = previous.filter(|old| old.extent == self.extent);
        let changed: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(index, row)| {
                previous.is_none_or(|old| match old.rows.get(*index) {
                    Some(prior) => !Arc::ptr_eq(prior, row) && prior.as_ref() != row.as_ref(),
                    None => true,
                })
            })
            .collect();
        if changed.is_empty()
            && previous
                .is_some_and(|old| old.cursor == self.cursor && old.tracking == self.tracking)
        {
            return Vec::new();
        }
        let mut output = String::from("\x1b[?2026h");
        if self.cursor.is_none() && (initial || visible) {
            output.push_str("\x1b[?25l");
        }
        if previous.is_none_or(|old| old.tracking != self.tracking) {
            output.push_str(match self.tracking {
                Tracking::Disabled => "\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l",
                Tracking::Motion => "\x1b[?1002h\x1b[?1003h\x1b[?1006h",
                _ => "\x1b[?1003l\x1b[?1002h\x1b[?1006h",
            });
        }
        if initial {
            output.push_str("\x1b]8;;\x1b\\\x1b[0m\x1b[2J");
        }
        for (index, row) in changed {
            write!(output, "\x1b[0m\x1b[{};1H", index + 1).unwrap();
            output.push_str(row);
        }
        output.push_str("\x1b[0m");
        if let Some(point) = self.cursor {
            write!(output, "\x1b[{};{}H", point.y + 1, point.x + 1).unwrap();
            if !visible {
                output.push_str("\x1b[?25h");
            }
        }
        output.push_str("\x1b[?2026l");
        output.into_bytes()
    }
}

impl crate::App {
    pub(super) fn direct(&self, places: &[workspace::Placement], world: u16) -> Option<Arc<str>> {
        if self.offset.x != 0 {
            return None;
        }
        let session = self.session()?;
        let width = self.viewport.width();
        let mut target = None;
        for place in places {
            let bottom = place.frame.y + place.frame.geometry.rows();
            if world >= place.frame.y && world <= bottom {
                if target.is_some() {
                    return None;
                }
                target = Some(*place);
            }
        }
        let place = target?;
        let right = place.frame.x + place.frame.geometry.columns();
        let bottom = place.frame.y + place.frame.geometry.rows();
        if right < session.geometry().columns() {
            return None;
        }
        if bottom < session.geometry().rows() && world == bottom {
            return None;
        }
        if session.header() && world == super::heading(place) {
            return None;
        }
        if place.rect.x != 0 || place.rect.geometry.columns() != width {
            return None;
        }
        let y = world.checked_sub(place.rect.y)?;
        if y >= place.rect.geometry.rows() {
            return None;
        }
        if self.preview(place, y).is_some() || self.overlay(place, y).is_some() {
            return None;
        }
        let screen = self.painted(place.pane)?;
        if screen.extent.width() != width {
            return None;
        }
        let row = usize::from(y + super::origin(screen, place));
        self.cached(place.pane, row, super::row::encode)
    }
}
