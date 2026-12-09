use std::sync::Arc;

use super::perform::Performer;
use crate::{Color, Encoding, Style, Tracking};

impl Performer<'_> {
    pub(super) fn insert(&mut self, count: u16) {
        let grid = self.core.active();
        let x = grid.cursor.x;
        let y = grid.cursor.y;
        let width = grid.width();
        if x >= width {
            if grid.buffer.rows[usize::from(y)].wrapped {
                Arc::make_mut(&mut grid.buffer).rows[usize::from(y)].wrapped = false;
            }
            return;
        }
        Arc::make_mut(&mut grid.buffer).rows[usize::from(y)].insert(x, count);
        grid.touch(y, x, width);
    }

    pub(super) fn delete(&mut self, count: u16) {
        let grid = self.core.active();
        let x = grid.cursor.x;
        let y = grid.cursor.y;
        let width = grid.width();
        if x >= width {
            if grid.buffer.rows[usize::from(y)].wrapped {
                Arc::make_mut(&mut grid.buffer).rows[usize::from(y)].wrapped = false;
            }
            return;
        }
        let end = x.saturating_add(count).min(width);
        let left = Arc::make_mut(&mut grid.buffer).rows[usize::from(y)].remove(x..end);
        grid.touch(y, left, width);
    }

    pub(super) fn wipe(&mut self, count: u16) {
        let style = self.core.style;
        let grid = self.core.active();
        let x = grid.cursor.x;
        let y = grid.cursor.y;
        let width = grid.width();
        if x >= width {
            return;
        }
        let end = x.saturating_add(count).min(width);
        let (left, right) =
            Arc::make_mut(&mut grid.buffer).rows[usize::from(y)].wipe(x..end, style);
        grid.touch(y, left, right);
    }

    pub(super) fn lines(&mut self, count: u16, insert: bool) {
        if insert && count == 0 {
            return;
        }
        let grid = self.core.active();
        if !grid.inside() {
            return;
        }
        let y = grid.cursor.y;
        let bottom = grid.bottom;
        let buffer = Arc::make_mut(&mut grid.buffer);
        let slice = &mut buffer.rows[usize::from(y)..=usize::from(bottom)];
        let moved = usize::from(count).min(slice.len());
        if insert {
            slice.rotate_right(moved);
            for row in &mut slice[..moved] {
                row.reset();
            }
            buffer.rows[usize::from(bottom)].wrapped = false;
        } else {
            for row in &mut slice[..moved] {
                row.reset();
            }
            slice.rotate_left(moved);
        }
        grid.soil(y..=bottom);
    }

    pub(super) fn toggle(&mut self, params: &vte::Params, enable: bool) {
        for param in params {
            match param {
                [1] => self.core.modes.cursor = enable,
                [6] => self.core.active().home(enable),
                [9] => self.track(Tracking::Press, enable),
                [25] => self.core.visible = enable,
                [47] => {
                    if self.core.modes.alternate != enable {
                        self.core.modes.alternate = enable;
                        let grid = self.core.active();
                        let height = grid.height();
                        grid.soil(0..=(height - 1));
                    }
                }
                [1000] => self.track(Tracking::Button, enable),
                [1002] => self.track(Tracking::Drag, enable),
                [1003] => self.track(Tracking::Motion, enable),
                [1005] => self.encode(Encoding::Utf8, enable),
                [1006] => self.encode(Encoding::Sgr, enable),
                [1049] => {
                    if enable {
                        let style = self.core.style;
                        self.core.active().save(style);
                        self.core.alternate.clear();
                        self.core.modes.alternate = true;
                    } else {
                        self.core.modes.alternate = false;
                        let grid = self.core.active();
                        let style = grid.restore();
                        let height = grid.height();
                        grid.soil(0..=(height - 1));
                        self.core.style = style;
                    }
                }
                [2004] => self.core.modes.paste = enable,
                [2026] => self.core.events.synchronize(enable),
                _ => self.core.events.discard(),
            }
        }
    }

    pub(super) fn attributes(&mut self, params: &vte::Params) {
        if params.is_empty() {
            self.core.style = Style::new();
            return;
        }
        let mut iter = params.iter();
        while let Some(group) = iter.next() {
            match group {
                [0] => self.core.style = Style::new(),
                [1] => self.core.style.strengthen(),
                [2] => self.core.style.soften(),
                [3] => self.core.style.slant(true),
                [4] => self.core.style.score(true),
                [7] => self.core.style.invert(true),
                [22] => self.core.style.normalize(),
                [23] => self.core.style.slant(false),
                [24] => self.core.style.score(false),
                [27] => self.core.style.invert(false),
                [code @ 30..=37] => {
                    let Some(index) = byte(*code) else { return };
                    self.core.style.paint(Color::Indexed(index - 30));
                }
                [38, 2, red, green, blue] => {
                    let Some(color) = rgb(*red, *green, *blue) else {
                        return;
                    };
                    self.core.style.paint(color);
                }
                [38, 5, index] => {
                    let Some(index) = byte(*index) else { return };
                    self.core.style.paint(Color::Indexed(index));
                }
                [38] => {
                    if !self.extended(&mut iter, true) {
                        return;
                    }
                }
                [39] => self.core.style.paint(Color::Default),
                [code @ 40..=47] => {
                    let Some(index) = byte(*code) else { return };
                    self.core.style.shade(Color::Indexed(index - 40));
                }
                [48, 2, red, green, blue] => {
                    let Some(color) = rgb(*red, *green, *blue) else {
                        return;
                    };
                    self.core.style.shade(color);
                }
                [48, 5, index] => {
                    let Some(index) = byte(*index) else { return };
                    self.core.style.shade(Color::Indexed(index));
                }
                [48] => {
                    if !self.extended(&mut iter, false) {
                        return;
                    }
                }
                [49] => self.core.style.shade(Color::Default),
                [code @ 90..=97] => {
                    let Some(index) = byte(*code) else { return };
                    self.core.style.paint(Color::Indexed(index - 82));
                }
                [code @ 100..=107] => {
                    let Some(index) = byte(*code) else { return };
                    self.core.style.shade(Color::Indexed(index - 92));
                }
                _ => self.core.events.discard(),
            }
        }
    }

    fn extended(&mut self, iter: &mut vte::ParamsIter<'_>, front: bool) -> bool {
        let Some(mode) = iter.next() else {
            return false;
        };
        let color = match mode {
            [2] => {
                let Some(red) = channel(iter) else {
                    return false;
                };
                let Some(green) = channel(iter) else {
                    return false;
                };
                let Some(blue) = channel(iter) else {
                    return false;
                };
                Color::Rgb(red, green, blue)
            }
            [5] => {
                let Some(index) = channel(iter) else {
                    return false;
                };
                Color::Indexed(index)
            }
            _ => {
                self.core.events.discard();
                return false;
            }
        };
        if front {
            self.core.style.paint(color);
        } else {
            self.core.style.shade(color);
        }
        true
    }

    fn track(&mut self, mode: Tracking, enable: bool) {
        if enable {
            self.core.modes.tracking = mode;
        } else if self.core.modes.tracking == mode {
            self.core.modes.tracking = Tracking::Disabled;
        }
    }

    fn encode(&mut self, encoding: Encoding, enable: bool) {
        if enable {
            self.core.modes.encoding = encoding;
        } else if self.core.modes.encoding == encoding {
            self.core.modes.encoding = Encoding::Legacy;
        }
    }
}

fn byte(value: u16) -> Option<u8> {
    u8::try_from(value).ok()
}

fn rgb(red: u16, green: u16, blue: u16) -> Option<Color> {
    Some(Color::Rgb(byte(red)?, byte(green)?, byte(blue)?))
}

fn channel(iter: &mut vte::ParamsIter<'_>) -> Option<u8> {
    match iter.next() {
        Some(&[value]) => byte(value),
        _ => None,
    }
}
