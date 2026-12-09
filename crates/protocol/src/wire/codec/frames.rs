use crate::Failure;
use terminal::{COLUMNS, LINKS, ROWS, Revision};

use super::super::{FRAME, History, Patch, Read, Scope, Screen, Span};
use super::reader::{Reader, Writer};

impl Writer<'_> {
    pub(super) fn screen(&mut self, state: &Screen) -> Result<(), Failure> {
        let width = usize::from(state.extent.width());
        let height = usize::from(state.extent.height());
        let total = width.checked_mul(height).ok_or(Failure::Payload)?;
        if state.cells.len() != total || state.wrapped.len() != height {
            return Err(Failure::Payload);
        }
        let links = u16::try_from(state.links.len()).map_err(|_| Failure::Payload)?;
        self.long(state.bytes);
        self.long(state.unsupported);
        self.long(state.bells);
        self.long(state.revision.value());
        self.extent(state.extent);
        self.cursor(state.cursor);
        self.modes(state.modes);
        self.bits(&state.wrapped);
        self.short(links);
        for uri in &state.links {
            self.text(uri)?;
        }
        self.cells(&state.cells);
        Ok(())
    }

    pub(super) fn patch(&mut self, state: &Patch) -> Result<(), Failure> {
        let height = usize::from(state.extent.height());
        if state.wrapped.len() != height {
            return Err(Failure::Payload);
        }
        let rows = u16::try_from(state.rows.len()).map_err(|_| Failure::Payload)?;
        self.long(state.bytes);
        self.long(state.unsupported);
        self.long(state.bells);
        self.long(state.base.value());
        self.long(state.revision.value());
        self.extent(state.extent);
        self.cursor(state.cursor);
        self.modes(state.modes);
        self.bits(&state.wrapped);
        self.short(rows);
        for span in &state.rows {
            let count = u16::try_from(span.cells.len()).map_err(|_| Failure::Payload)?;
            self.short(span.row);
            self.short(span.start);
            self.short(count);
            self.cells(&span.cells);
        }
        Ok(())
    }

    pub(super) fn history(&mut self, state: &History) -> Result<(), Failure> {
        let bytes = u64::try_from(state.bytes).map_err(|_| Failure::Payload)?;
        self.long(state.ticket);
        self.scope(&state.scope);
        self.long(state.start);
        self.long(state.next);
        self.long(state.top);
        self.short(state.column);
        self.long(bytes);
        self.long(state.evicted);
        self.screen(&state.screen)
    }

    pub(super) fn scope(&mut self, value: &Scope) {
        self.raw(&value.host);
        self.identity(value.pane);
        self.long(value.epoch);
    }

    pub(super) fn read(&mut self, value: &Read) {
        self.long(value.ticket);
        self.short(value.back);
        self.short(value.column);
        let flags = u8::from(value.scope.is_some()) | (u8::from(value.top.is_some()) << 1);
        self.byte(flags);
        if let Some(target) = &value.scope {
            self.scope(target);
        }
        if let Some(top) = value.top {
            self.long(top);
        }
    }
}

impl Reader<'_> {
    pub(super) fn view(&mut self) -> Result<Screen, Failure> {
        let bytes = self.long()?;
        let unsupported = self.long()?;
        let bells = self.long()?;
        let revision = Revision::new(self.long()?);
        let extent = self.extent()?;
        if extent.width() > COLUMNS || extent.height() > ROWS {
            return Err(Failure::Payload);
        }
        let cursor = self.cursor()?;
        let modes = self.modes()?;
        let height = usize::from(extent.height());
        let total = usize::from(extent.width())
            .checked_mul(height)
            .ok_or(Failure::Payload)?;
        let wrapped = self.bits(height)?;
        let count = usize::from(self.short()?);
        if count > LINKS || count.saturating_mul(4) > self.rest().len() {
            return Err(Failure::Payload);
        }
        let mut links = Vec::with_capacity(count);
        for _ in 0..count {
            links.push(self.text(FRAME)?);
        }
        let cells = self.cells(total)?;
        Ok(Screen {
            bytes,
            unsupported,
            bells,
            revision,
            extent,
            cursor,
            modes,
            cells,
            wrapped,
            links,
        })
    }

    pub(super) fn delta(&mut self) -> Result<Patch, Failure> {
        let bytes = self.long()?;
        let unsupported = self.long()?;
        let bells = self.long()?;
        let base = Revision::new(self.long()?);
        let revision = Revision::new(self.long()?);
        let extent = self.extent()?;
        if revision <= base || extent.width() > COLUMNS || extent.height() > ROWS {
            return Err(Failure::Payload);
        }
        let width = usize::from(extent.width());
        let height = usize::from(extent.height());
        let mut budget = width * height;
        let cursor = self.cursor()?;
        let modes = self.modes()?;
        let wrapped = self.bits(height)?;
        let count = usize::from(self.short()?);
        if count.saturating_mul(6) > self.rest().len() {
            return Err(Failure::Payload);
        }
        let mut rows = Vec::with_capacity(count);
        for _ in 0..count {
            let row = self.short()?;
            let start = self.short()?;
            let length = usize::from(self.short()?);
            if usize::from(row) >= height
                || usize::from(start).saturating_add(length) > width
                || length > budget
            {
                return Err(Failure::Payload);
            }
            budget -= length;
            let cells = self.cells(length)?;
            rows.push(Span { row, start, cells });
        }
        Ok(Patch {
            bytes,
            unsupported,
            bells,
            base,
            revision,
            extent,
            cursor,
            modes,
            wrapped,
            rows,
        })
    }

    pub(super) fn history(&mut self) -> Result<History, Failure> {
        let ticket = self.long()?;
        let target = self.scope()?;
        let start = self.long()?;
        let next = self.long()?;
        let top = self.long()?;
        let column = self.short()?;
        let bytes = usize::try_from(self.long()?).map_err(|_| Failure::Payload)?;
        let evicted = self.long()?;
        let screen = self.view()?;
        Ok(History {
            ticket,
            scope: target,
            start,
            next,
            top,
            column,
            bytes,
            evicted,
            screen,
        })
    }

    pub(super) fn scope(&mut self) -> Result<Scope, Failure> {
        Ok(Scope {
            host: self.array::<16>()?,
            pane: self.identity()?,
            epoch: self.long()?,
        })
    }

    pub(super) fn read(&mut self) -> Result<Read, Failure> {
        let ticket = self.long()?;
        let back = self.short()?;
        let column = self.short()?;
        let flags = self.byte()?;
        if flags > 3 {
            return Err(Failure::Payload);
        }
        let target = if (flags & 1) != 0 {
            Some(self.scope()?)
        } else {
            None
        };
        let top = if (flags & 2) != 0 {
            Some(self.long()?)
        } else {
            None
        };
        Ok(Read {
            ticket,
            back,
            scope: target,
            top,
            column,
        })
    }
}
