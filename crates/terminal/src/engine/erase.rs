use std::sync::Arc;

use super::perform::Performer;

impl Performer<'_> {
    pub(super) fn vertical(&mut self, amount: u16, forward: bool) {
        let grid = self.core.active();
        let inside = grid.inside();
        if forward {
            let limit = if inside {
                grid.bottom
            } else {
                grid.height() - 1
            };
            grid.cursor.y = grid.cursor.y.saturating_add(amount).min(limit);
        } else {
            let limit = if inside { grid.top } else { 0 };
            grid.cursor.y = grid.cursor.y.saturating_sub(amount).max(limit);
        }
    }

    pub(super) fn display(&mut self, mode: u16, scrollback: bool, params: &vte::Params) {
        let style = self.core.style;
        match mode {
            0 => {
                let grid = self.core.active();
                let y = grid.cursor.y;
                let x = grid.cursor.x;
                let width = grid.width();
                let height = grid.height();
                let buffer = Arc::make_mut(&mut grid.buffer);
                let (left, right) = buffer.rows[usize::from(y)].wipe(x..width, style);
                for row in &mut buffer.rows[usize::from(y) + 1..] {
                    row.clear(style);
                }
                grid.touch(y, left, right);
                if y + 1 < height {
                    grid.soil((y + 1)..=(height - 1));
                }
            }
            1 => {
                let grid = self.core.active();
                let y = grid.cursor.y;
                let width = grid.width();
                let end = grid.cursor.x.min(width - 1) + 1;
                let buffer = Arc::make_mut(&mut grid.buffer);
                for row in &mut buffer.rows[..usize::from(y)] {
                    row.clear(style);
                }
                let (left, right) = buffer.rows[usize::from(y)].wipe(0..end, style);
                if y > 0 {
                    grid.soil(0..=(y - 1));
                }
                grid.touch(y, left, right);
            }
            2 => {
                let grid = self.core.active();
                let height = grid.height();
                let buffer = Arc::make_mut(&mut grid.buffer);
                for row in &mut buffer.rows {
                    row.clear(style);
                }
                grid.soil(0..=(height - 1));
                self.core.events.clear(!self.core.modes.alternate);
            }
            3 => {
                if scrollback && !self.core.modes.alternate {
                    self.core.events.history.clear();
                    self.core.events.clear(true);
                    self.epochs += 1;
                }
            }
            _ => self.fallback(params, b"", 'J'),
        }
    }

    pub(super) fn line(&mut self, mode: u16, params: &vte::Params) {
        let style = self.core.style;
        let grid = self.core.active();
        let y = grid.cursor.y;
        let width = grid.width();
        match mode {
            0 => {
                let x = grid.cursor.x;
                let (left, right) =
                    Arc::make_mut(&mut grid.buffer).rows[usize::from(y)].wipe(x..width, style);
                grid.touch(y, left, right);
            }
            1 => {
                let end = grid.cursor.x.min(width - 1) + 1;
                let (left, right) =
                    Arc::make_mut(&mut grid.buffer).rows[usize::from(y)].wipe(0..end, style);
                grid.touch(y, left, right);
            }
            2 => {
                Arc::make_mut(&mut grid.buffer).rows[usize::from(y)].clear(style);
                grid.touch(y, 0, width);
            }
            _ => self.fallback(params, b"", 'K'),
        }
    }
}
