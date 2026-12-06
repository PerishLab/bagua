#[cfg(test)]
mod checks;
mod picker;
mod scan;

pub(crate) use picker::Picker;

use crate::App;
use crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind};
use protocol::Failure;
use std::ops::Range;
use workspace::{Id, Placement};

impl App {
    pub(crate) fn links(&mut self) -> Result<(), Failure> {
        let Some((pane, items)) = self.candidates()? else {
            self.status("No links in pane");
            return Ok(());
        };
        self.cancel();
        self.links = Some(Picker::new(pane, items));
        self.dirty = true;
        Ok(())
    }

    fn candidates(&self) -> Result<Option<(Id, Vec<String>)>, Failure> {
        let Some(pane) = self.focus() else {
            return Ok(None);
        };
        let Some(place) = self.placement(pane)? else {
            return Ok(None);
        };
        let Some(screen) = self.painted(pane) else {
            return Ok(None);
        };
        let rect = place.rect;
        let columns = self.offset.x.saturating_sub(rect.x)
            ..(self.offset.x + self.viewport.width())
                .saturating_sub(rect.x)
                .min(rect.geometry.columns());
        let origin = crate::draw::origin(screen, place);
        let rows = self.band(place);
        let items = scan::scan(screen, columns, rows.start + origin..rows.end + origin);
        Ok((!items.is_empty()).then_some((pane, items)))
    }

    fn placement(&self, pane: Id) -> Result<Option<Placement>, Failure> {
        if let Some(place) = self.projection() {
            return Ok((place.pane == pane).then_some(place));
        }
        Ok(self
            .placements()?
            .into_iter()
            .find(|place| place.pane == pane))
    }

    fn band(&self, place: Placement) -> Range<u16> {
        let rect = place.rect;
        self.offset.y.saturating_sub(rect.y)
            ..(self.offset.y + self.viewport.height())
                .saturating_sub(rect.y)
                .min(rect.geometry.rows())
    }

    pub fn picking(&self) -> bool {
        self.links.is_some()
    }

    pub(crate) fn unlink(&mut self) {
        if self.links.take().is_some() {
            self.dirty = true;
        }
    }

    pub(crate) fn preview(&self, place: Placement, row: u16) -> Option<(String, bool)> {
        let picker = self
            .links
            .as_ref()
            .filter(|picker| picker.pane == place.pane)?;
        let rows = self.band(place);
        rows.contains(&row)
            .then(|| picker.line(rows.end - rows.start, row - rows.start))
    }

    pub fn pick(&mut self, key: KeyCode) -> Result<Option<String>, Failure> {
        let Some(picker) = &mut self.links else {
            return Ok(None);
        };
        match key {
            KeyCode::Esc | KeyCode::Backspace => self.unlink(),
            KeyCode::Up | KeyCode::Char('k') => picker.step(-1),
            KeyCode::Down | KeyCode::Char('j') => picker.step(1),
            KeyCode::Enter => self.capture()?,
            KeyCode::Char(number @ '1'..='9') => {
                if picker.select(usize::from(number as u8 - b'1')) {
                    self.dirty = true;
                    self.capture()?;
                }
            }
            KeyCode::Char('o') => return Ok(Some(picker.selected().into())),
            _ => return Ok(None),
        }
        self.dirty = true;
        Ok(None)
    }

    pub fn capture(&mut self) -> Result<(), Failure> {
        let text = self
            .links
            .as_ref()
            .ok_or(Failure::Target)?
            .selected()
            .into();
        self.store(text)?;
        self.unlink();
        self.status("Copied link");
        Ok(())
    }

    pub fn opened(&mut self) {
        self.unlink();
        self.status("Opening link");
    }

    pub(crate) fn steer(&mut self, event: MouseEvent) -> Result<(), Failure> {
        if !self.mouse.enabled {
            return Ok(());
        }
        if event.kind == MouseEventKind::Down(MouseButton::Right) {
            self.unlink();
            return Ok(());
        }
        let Some(pane) = self.links.as_ref().map(|picker| picker.pane) else {
            return Ok(());
        };
        let Some(place) = self.placement(pane)? else {
            return Ok(());
        };
        let rect = place.rect;
        let span = self.span(rect.x, rect.x + rect.geometry.columns());
        let row = event.row.checked_sub(self.decor.status.inset());
        if !span.contains(&event.column) || row.is_none_or(|row| row >= self.viewport.height()) {
            return Ok(());
        }
        let world = row.unwrap() + self.offset.y;
        if world < rect.y || !self.band(place).contains(&(world - rect.y)) {
            return Ok(());
        }
        match event.kind {
            MouseEventKind::ScrollUp => self.pick(KeyCode::Up)?,
            MouseEventKind::ScrollDown => self.pick(KeyCode::Down)?,
            _ => None,
        };
        Ok(())
    }
}
