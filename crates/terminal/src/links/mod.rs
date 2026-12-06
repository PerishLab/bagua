mod scanner;
mod sheet;

pub use scanner::hyperlink;

use crate::{Extent, Point, events::Events};
use scanner::{Scanner, Token};
use sheet::Sheet;
use std::{num::NonZeroU8, sync::Arc};

#[derive(Clone, Default)]
pub(crate) struct Table {
    links: Vec<String>,
    slots: Vec<Option<NonZeroU8>>,
    width: u16,
}

impl Table {
    pub fn links(&self) -> Vec<String> {
        self.links.clone()
    }

    pub fn slot(&self, point: Point) -> Option<NonZeroU8> {
        let index = usize::from(point.y)
            .checked_mul(usize::from(self.width))?
            .checked_add(usize::from(point.x))?;
        self.slots.get(index).copied().flatten()
    }
}

pub(crate) struct Links {
    scanner: Scanner,
    active: [Option<Arc<str>>; 2],
    primary: Sheet,
    alternate: Sheet,
    cursors: [u16; 2],
    recent: Option<(char, u16)>,
}

impl Links {
    pub fn new(extent: Extent) -> Self {
        Self {
            scanner: Scanner::default(),
            active: [None, None],
            primary: Sheet::new(extent),
            alternate: Sheet::new(extent),
            cursors: [0; 2],
            recent: None,
        }
    }

    pub fn step(&mut self, target: &mut vt100::Parser<Events>, byte: u8) {
        let before = target.screen().cursor_position();
        let alternate = target.screen().alternate_screen();
        let mut tokens = [None, None];
        self.scanner.step(byte, &mut tokens);
        target.process(std::slice::from_ref(&byte));
        if alternate != target.screen().alternate_screen() {
            self.cursors[usize::from(alternate)] = before.0;
        }
        for token in tokens.into_iter().flatten() {
            self.apply(target, before, token);
        }
    }

    pub fn resize(&mut self, screen: &vt100::Screen, extent: Extent) {
        self.cursors[usize::from(screen.alternate_screen())] = screen.cursor_position().0;
        self.cursors[0] = self.primary.resize(self.cursors[0], extent, true);
        self.cursors[1] = self.alternate.resize(self.cursors[1], extent, false);
    }

    pub fn table(&self, screen: &vt100::Screen) -> Table {
        if screen.alternate_screen() {
            self.alternate.table(screen)
        } else {
            self.primary.table(screen)
        }
    }

    fn sheet(&mut self, alternate: bool) -> &mut Sheet {
        if alternate {
            &mut self.alternate
        } else {
            &mut self.primary
        }
    }

    fn apply(&mut self, target: &mut vt100::Parser<Events>, before: (u16, u16), token: Token) {
        match token {
            Token::Link { uri, mut delta } => {
                let screen = target.screen();
                let alternate = screen.alternate_screen();
                let chosen = uri
                    .as_ref()
                    .and_then(|uri| self.sheet(alternate).admit(uri, screen));
                if uri.is_some() && chosen.is_none() {
                    delta += 1;
                }
                self.active[usize::from(alternate)] = chosen;
                target.callbacks_mut().adjust(delta);
            }
            Token::Adjust(delta) => target.callbacks_mut().adjust(delta),
            Token::Print(ch) => self.printed(target.screen(), before, ch),
            Token::Control(10..=12) => {
                let sheet = self.sheet(target.screen().alternate_screen());
                if before.0 == sheet.bottom {
                    sheet.up(1);
                }
            }
            Token::Control(_) => {}
            Token::Escape(b'M') => {
                let sheet = self.sheet(target.screen().alternate_screen());
                let extra = 1_u16.saturating_sub(before.0);
                let clamped = u16::from(before.0 == sheet.top && sheet.top > 0);
                sheet.down(extra + clamped);
            }
            Token::Escape(b'c') => {
                self.active = [None, None];
                self.recent = None;
                self.primary.clear();
                self.alternate.clear();
            }
            Token::Escape(_) => {}
            Token::Csi {
                prefix,
                params,
                count,
                action,
            } => self.csi(target.screen(), before, (prefix, action), &params[..count]),
        }
    }

    fn printed(&mut self, screen: &vt100::Screen, before: (u16, u16), ch: char) {
        let cols = screen.size().1.get();
        let after = screen.cursor_position();
        if after.1 == 0 {
            return;
        }
        let probe = after.1 - 1;
        let base = if probe > 0
            && screen
                .cell(after.0, probe)
                .is_some_and(|cell| cell.is_wide_continuation())
        {
            probe - 1
        } else {
            probe
        };
        let Some(cell) = screen.cell(after.0, base) else {
            return;
        };
        let alternate = screen.alternate_screen();
        let width = if cell.is_wide() { 2 } else { 1 };
        let printed = after != before || cell.contents().chars().eq([ch]);
        let chosen = self.active[usize::from(alternate)].clone();
        if printed {
            self.recent = Some((ch, width));
        }
        let sheet = self.sheet(alternate);
        if printed && before.1 + width > cols && before.0 == sheet.bottom {
            sheet.up(1);
        }
        let point = Point {
            x: base,
            y: after.0,
        };
        if !printed {
            sheet.refresh(point, cell.contents());
            return;
        }
        sheet.assign(point, chosen.clone(), cell.contents());
        if cell.is_wide() {
            sheet.assign(
                Point {
                    x: base + 1,
                    y: after.0,
                },
                chosen,
                "",
            );
        }
    }

    fn repeat(&mut self, screen: &vt100::Screen, before: (u16, u16), count: u16) {
        let Some((ch, width)) = self.recent else {
            return;
        };
        let (rows, cols) = (screen.size().0.get(), screen.size().1.get());
        if width > cols {
            return;
        }
        let mut buffer = [0_u8; 4];
        let text = ch.encode_utf8(&mut buffer);
        let alternate = screen.alternate_screen();
        let chosen = self.active[usize::from(alternate)].clone();
        let sheet = self.sheet(alternate);
        let (mut row, mut col) = before;
        for _ in 0..count {
            if col + width > cols {
                col = 0;
                if row == sheet.bottom {
                    sheet.up(1);
                } else if row < sheet.bottom {
                    row += 1;
                } else {
                    row = (row + 1).min(rows - 1);
                }
            }
            sheet.assign(Point { x: col, y: row }, chosen.clone(), text);
            if width == 2 {
                sheet.assign(Point { x: col + 1, y: row }, chosen.clone(), "");
            }
            col += width;
        }
    }

    fn csi(
        &mut self,
        screen: &vt100::Screen,
        before: (u16, u16),
        command: (Option<u8>, u8),
        params: &[u16],
    ) {
        let (rows, cols) = (screen.size().0.get(), screen.size().1.get());
        let raw = params.first().copied().unwrap_or(0);
        let one = raw.max(1);
        if command == (None, b'b') {
            self.repeat(screen, before, one);
            return;
        }
        if command == (Some(b'?'), b'h') {
            if params.contains(&1049) {
                self.alternate.clear();
                self.active[1] = None;
            }
            return;
        }
        let sheet = self.sheet(screen.alternate_screen());
        let point = Point {
            x: before.1,
            y: before.0,
        };
        match command {
            (None, b'@') => sheet.shift(point, one, true),
            (None, b'P') => sheet.shift(point, one, false),
            (None, b'X') => sheet.blank(point.y, point.x..point.x.saturating_add(one).min(cols)),
            (None, b'L') => sheet.insert(point.y, one),
            (None, b'M') => sheet.delete(point.y, one),
            (None, b'S') => sheet.up(one),
            (None, b'T') => sheet.down(one),
            (None | Some(b'?'), b'K') => match raw {
                0 => sheet.blank(point.y, point.x..cols),
                1 => sheet.blank(point.y, 0..point.x.min(cols - 1) + 1),
                2 => sheet.blank(point.y, 0..cols),
                _ => {}
            },
            (None | Some(b'?'), b'J') => match raw {
                0 => {
                    sheet.blank(point.y, point.x..cols);
                    for row in point.y + 1..rows {
                        sheet.blank(row, 0..cols);
                    }
                }
                1 => {
                    for row in 0..point.y {
                        sheet.blank(row, 0..cols);
                    }
                    sheet.blank(point.y, 0..point.x.min(cols - 1) + 1);
                }
                2 => sheet.wipe(),
                3 => sheet.past = 0,
                _ => {}
            },
            (None, b'r') => {
                let second = params.get(1).copied().unwrap_or(0);
                sheet.region(one, if second == 0 { rows } else { second });
            }
            _ => {}
        }
    }
}
