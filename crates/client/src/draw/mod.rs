#[cfg(test)]
mod checks;
mod format;
mod frame;
#[cfg(test)]
mod incremental;
mod paint;
mod resize;
mod row;
mod status;
use crate::{App, app::preferences::Component};
pub use paint::Paint;
use protocol::{Failure, wire::Screen};
use row::{Row, tone};
use std::sync::Arc;
use terminal::{Extent, Point};
use workspace::Placement;

impl App {
    pub fn draw(&self) -> Result<Vec<u8>, Failure> {
        Ok(self.paint()?.render(None))
    }

    pub fn paint(&self) -> Result<Paint, Failure> {
        let mut body = Vec::with_capacity(usize::from(self.viewport.height()));
        let projection = self.projection();
        let places = match projection {
            Some(place) => vec![place],
            None => self.placements()?,
        };
        for y in 0..self.viewport.height() {
            let world = y + self.offset.y;
            if let Some(cached) = self.direct(&places, world) {
                body.push(cached);
                continue;
            }
            let mut row = Row::new(self.viewport.width());
            for place in &places {
                self.border(&mut row, *place, world);
                self.content(&mut row, *place, world);
                self.header(&mut row, *place, world);
            }
            body.push(row.encode().into());
        }
        let mut bars: Vec<Arc<str>> = self
            .bars()
            .into_iter()
            .map(|row| row.encode().into())
            .collect();
        let rows = if self.decor.status.inset() > 0 {
            bars.extend(body);
            bars
        } else {
            body.extend(bars);
            body
        };
        let extent =
            Extent::new(self.viewport.width(), rows.len() as u16).ok_or(Failure::Capacity)?;
        let mut cursor = self.cursor(&places);
        if let Some(point) = &mut cursor {
            point.y += self.decor.status.inset();
        }
        let paint = Paint {
            tracking: if self.picking() && self.mouse.enabled {
                terminal::Tracking::Drag
            } else {
                self.tracking()
            },
            rows,
            cursor,
            extent,
        };
        paint.check()?;
        Ok(paint)
    }

    pub(crate) fn span(&self, start: u16, end: u16) -> std::ops::Range<u16> {
        start
            .saturating_sub(self.offset.x)
            .min(self.viewport.width())
            ..end.saturating_sub(self.offset.x).min(self.viewport.width())
    }

    fn content(&self, row: &mut Row, place: Placement, world: u16) {
        let Some(y) = world.checked_sub(place.rect.y) else {
            return;
        };
        if y >= place.rect.geometry.rows() {
            return;
        }
        if let Some((text, active)) = self.preview(place, y).or_else(|| self.overlay(place, y)) {
            let span = self.span(place.rect.x, place.rect.x + place.rect.geometry.columns());
            row.label(span, &text, tone(false, 0, active));
            return;
        }
        let Some(screen) = self.painted(place.pane) else {
            return;
        };
        let y = y + origin(screen, place);
        if y >= screen.extent.height() {
            return;
        }
        let columns = screen.extent.width().min(place.rect.geometry.columns());
        for x in 0..columns {
            let Some(local) = (place.rect.x + x).checked_sub(self.offset.x) else {
                continue;
            };
            if local >= self.viewport.width() {
                continue;
            }
            let mut cell =
                screen.cells[usize::from(y) * usize::from(screen.extent.width()) + usize::from(x)];
            let mut uri = cell
                .link
                .and_then(|slot| screen.links.get(usize::from(slot.get() - 1)))
                .cloned();
            let selected = self.selection.as_ref().is_some_and(|selection| {
                selection.contains(place.pane, Point { x, y })
                    || (cell.width == 2 && selection.contains(place.pane, Point { x: x + 1, y }))
            });
            if selected {
                cell.style.flip();
            }
            if cell.width == 2 && x + 1 == columns {
                cell.text.clear();
                cell.width = 1;
                uri = None;
            }
            row.put(local, cell, uri);
        }
    }

    fn border(&self, row: &mut Row, place: Placement, world: u16) {
        let Some(session) = self.session() else {
            return;
        };
        let rect = place.frame;
        let right = rect.x + rect.geometry.columns();
        let bottom = rect.y + rect.geometry.rows();
        let style = tone(false, 0, false);
        if right < session.geometry().columns() && (rect.y..bottom).contains(&world) {
            let span = self.span(right, right + 1);
            row.label(span, "|", style);
        }
        if bottom < session.geometry().rows() && world == bottom {
            let span = self.span(rect.x, right);
            row.label(
                span.clone(),
                &"-".repeat(usize::from(span.end - span.start)),
                style,
            );
        }
    }

    fn header(&self, row: &mut Row, place: Placement, world: u16) {
        if !self.session().is_some_and(|session| session.header()) || world != heading(place) {
            return;
        }
        let span = self.span(
            place.frame.x,
            place.frame.x + place.frame.geometry.columns(),
        );
        if !self.captions(place.pane, span.clone()).is_empty() {
            let style = format::Theme::header(&self.decor.header, true).active;
            let body = self.stamp(row, place.pane, span, style);
            for (range, _, caption) in self.captions(place.pane, body) {
                row.label(
                    range,
                    &caption,
                    tone(false, 0, self.focus() == Some(place.pane)),
                );
            }
            return;
        }
        if self.label(row, place) {
            return;
        }
        let active = self.focus() == Some(place.pane);
        let decor = &self.decor.header;
        let theme = format::Theme::header(decor, active);
        let style = theme.base;
        let text: Vec<_> = decor
            .components
            .iter()
            .map(|component| match component {
                Component::Pane => format!("p{} {}", place.pane.value(), self.activity(place.pane)),
                Component::Command => self
                    .observed(place.pane)
                    .map_or_else(|| "cmd?".into(), |state| format!("cmd~{}", state.command)),
                Component::Cwd => self
                    .observed(place.pane)
                    .map_or_else(|| "cwd?".into(), |state| format!("cwd~{}", state.cwd)),
                _ => String::new(),
            })
            .collect();
        if decor.border {
            row.label(
                span.clone(),
                &"─".repeat(usize::from(span.end.saturating_sub(span.start))),
                tone(false, 0, false),
            );
        } else {
            row.fill(span.clone(), style);
        }
        let body = self.stamp(row, place.pane, span, theme.active);
        row.label(body, &text.join(" | "), style);
    }

    pub(super) fn activity(&self, pane: workspace::Id) -> &'static str {
        let state = self
            .session()
            .into_iter()
            .flat_map(|s| s.windows())
            .flat_map(|w| w.panes())
            .find(|p| p.id() == pane)
            .map(|p| p.state());
        match state {
            Some(workspace::State::Running) => "run",
            Some(workspace::State::Pending) => "pending",
            Some(workspace::State::Failed) => "failed",
            Some(workspace::State::Exited(_)) => "exited",
            None => "?",
        }
    }

    fn cursor(&self, places: &[Placement]) -> Option<Point> {
        let focus = self.focus()?;
        if self.reading().is_some() || self.picking() {
            return None;
        }
        let screen = self.painted(focus)?;
        if !screen.cursor.visible || self.selection.is_some() || self.history(focus).is_some() {
            return None;
        }
        let place = *places.iter().find(|p| p.pane == focus)?;
        if screen.extent.width() != place.rect.geometry.columns() {
            return None;
        }
        let point = screen.cursor.position;
        let x = (place.rect.x + point.x).checked_sub(self.offset.x)?;
        let y = (place.rect.y + point.y - origin(screen, place)).checked_sub(self.offset.y)?;
        (x < self.viewport.width() && y < self.viewport.height()).then_some(Point { x, y })
    }
}

pub(crate) fn origin(screen: &Screen, place: Placement) -> u16 {
    let rows = place.rect.geometry.rows();
    if rows >= screen.extent.height() {
        return 0;
    }
    let cursor = screen.cursor.position.y;
    let width = usize::from(screen.extent.width());
    let start = usize::from(cursor).saturating_add(1);
    let found = (start..usize::from(screen.extent.height()))
        .rfind(|&row| {
            screen
                .cells
                .get(row * width..(row + 1) * width)
                .is_some_and(|slice| slice.iter().any(terminal::Cell::occupied))
        })
        .map(|row| row as u16);
    let target = match found {
        Some(row) if row.saturating_sub(cursor) < rows => row,
        _ => cursor,
    };
    target.saturating_sub(rows - 1)
}

pub(super) fn heading(place: Placement) -> u16 {
    if place.rect.y > place.frame.y {
        place.frame.y
    } else {
        place.frame.y + place.frame.geometry.rows() - 1
    }
}
