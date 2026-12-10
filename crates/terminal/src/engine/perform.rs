use std::sync::Arc;

use super::grid::{Grid, Stamp};
use crate::events::{Events, Posture, Sequence};
use crate::links::Outcome;
use crate::{Modes, Point, Style};

pub(crate) struct Core {
    pub primary: Grid,
    pub alternate: Grid,
    pub style: Style,
    pub modes: Modes,
    pub visible: bool,
    pub recent: Option<char>,
    pub events: Events,
}

impl Core {
    pub fn grid(&self) -> &Grid {
        if self.modes.alternate {
            &self.alternate
        } else {
            &self.primary
        }
    }

    pub fn active(&mut self) -> &mut Grid {
        if self.modes.alternate {
            &mut self.alternate
        } else {
            &mut self.primary
        }
    }

    pub fn stamp(&self) -> Stamp {
        Stamp {
            style: self.style,
            link: self.grid().link,
        }
    }
}

pub(crate) struct Performer<'a> {
    pub core: &'a mut Core,
    pub epochs: u64,
    pub escaped: bool,
}

impl Performer<'_> {
    pub fn ascii(&mut self, slice: &[u8]) {
        let stamp = self.core.stamp();
        let grid = if self.core.modes.alternate {
            &mut self.core.alternate
        } else {
            &mut self.core.primary
        };
        if let Some(last) = grid.ascii(slice, stamp, &mut self.core.events.history) {
            self.core.recent = Some(last);
        }
    }

    pub fn character(&mut self, value: char) {
        if value == '\u{fffd}' || ('\u{80}'..'\u{a0}').contains(&value) {
            self.core.events.discard();
            return;
        }
        let stamp = self.core.stamp();
        let grid = if self.core.modes.alternate {
            &mut self.core.alternate
        } else {
            &mut self.core.primary
        };
        if let Some(last) = grid.glyph(value, stamp, &mut self.core.events.history) {
            self.core.recent = Some(last);
        }
    }

    pub fn control(&mut self, byte: u8) {
        if matches!(byte, 0x18 | 0x1a) {
            self.escaped = false;
        }
        match byte {
            0x07 => self.core.events.bell(),
            0x08 => {
                let grid = self.core.active();
                grid.cursor.x = grid.cursor.x.saturating_sub(1);
            }
            0x09 => {
                let grid = self.core.active();
                let width = grid.width();
                let next = (grid.cursor.x - (grid.cursor.x % 8)).saturating_add(8);
                grid.cursor.x = next.min(width - 1);
            }
            0x0a..=0x0c => {
                let grid = if self.core.modes.alternate {
                    &mut self.core.alternate
                } else {
                    &mut self.core.primary
                };
                grid.advance(1, &mut self.core.events.history);
            }
            0x0d => self.core.active().cursor.x = 0,
            0x0e | 0x0f => {}
            _ => self.core.events.discard(),
        }
    }

    pub fn escape(&mut self, intermediates: &[u8], byte: u8) {
        self.escaped = false;
        if !intermediates.is_empty() {
            self.core.events.discard();
            return;
        }
        match byte {
            b'7' => {
                let style = self.core.style;
                self.core.active().save(style);
            }
            b'8' => self.core.style = self.core.active().restore(),
            b'=' => self.core.modes.numeric = true,
            b'>' => self.core.modes.numeric = false,
            b'M' => self.core.active().reverse(1),
            b'c' => self.reset(),
            b'g' => self.core.events.bell(),
            _ => self.core.events.discard(),
        }
    }

    pub fn sequence(&mut self, params: &vte::Params, intermediates: &[u8], action: char) {
        self.escaped = false;
        match intermediates {
            b"" => self.standard(params, action),
            b" " if action == 'q' => {
                if single(params, 0) > 6 {
                    self.core.events.discard();
                }
            }
            b"?" => self.private(params, action),
            _ => self.fallback(params, intermediates, action),
        }
    }

    pub fn outcome(&mut self, outcome: Outcome, st: bool) {
        match outcome {
            Outcome::Link(None) => self.core.active().link = None,
            Outcome::Link(Some(uri)) => {
                let grid = self.core.active();
                let slot = Arc::make_mut(&mut grid.buffer).admit(&uri);
                grid.link = slot;
                if slot.is_none() {
                    self.core.events.discard();
                }
            }
            Outcome::Rejected => {
                self.core.active().link = None;
                self.core.events.discard();
            }
            Outcome::Aborted => self.core.active().link = None,
            Outcome::Silent => {
                if st {
                    self.core.events.discard();
                }
            }
            Outcome::Unsupported => {
                self.core.events.penalize(if st { 2 } else { 1 });
            }
        }
    }

    fn reset(&mut self) {
        self.core.primary.clear();
        self.core.alternate.clear();
        self.core.style = Style::new();
        self.core.modes = Modes::default();
        self.core.visible = true;
        self.core.recent = None;
        self.core.events.history.clear();
        self.core.events.clear(true);
        self.core.events.reset();
        self.epochs += 1;
    }

    fn standard(&mut self, params: &vte::Params, action: char) {
        match action {
            '@' => self.insert(single(params, 1)),
            'A' => self.vertical(single(params, 1), false),
            'B' => self.vertical(single(params, 1), true),
            'C' => {
                let grid = self.core.active();
                let limit = grid.width() - 1;
                grid.cursor.x = grid.cursor.x.saturating_add(single(params, 1)).min(limit);
            }
            'D' => {
                let grid = self.core.active();
                grid.cursor.x = grid.cursor.x.saturating_sub(single(params, 1));
            }
            'E' => {
                self.core.active().cursor.x = 0;
                self.vertical(single(params, 1), true);
            }
            'F' => {
                self.core.active().cursor.x = 0;
                self.vertical(single(params, 1), false);
            }
            'G' | '`' => {
                let grid = self.core.active();
                let limit = grid.width() - 1;
                grid.cursor.x = (single(params, 1) - 1).min(limit);
            }
            'H' | 'f' => {
                let (row, col) = pair(params, 1, 1);
                self.core.active().locate(Point {
                    x: col - 1,
                    y: row - 1,
                });
            }
            'J' => self.display(single(params, 0), true, params),
            'K' => self.line(single(params, 0), params),
            'L' => self.lines(single(params, 1), true),
            'M' => self.lines(single(params, 1), false),
            'P' => self.delete(single(params, 1)),
            'S' => {
                let count = single(params, 1);
                let grid = if self.core.modes.alternate {
                    &mut self.core.alternate
                } else {
                    &mut self.core.primary
                };
                grid.up(count, &mut self.core.events.history);
            }
            'T' => self.core.active().down(single(params, 1)),
            'X' => self.wipe(single(params, 1)),
            'b' => {
                if let Some(value) = self.core.recent {
                    for _ in 0..single(params, 1) {
                        self.character(value);
                    }
                }
            }
            'd' => {
                let grid = self.core.active();
                let limit = grid.height() - 1;
                grid.cursor.y = (single(params, 1) - 1).min(limit);
            }
            'm' => self.attributes(params),
            'r' => {
                let height = self.core.grid().height();
                let (top, bottom) = pair(params, 1, height);
                self.core.active().region(top - 1, bottom - 1);
            }
            't' if first(params) == Some(8) => {}
            _ => self.fallback(params, b"", action),
        }
    }

    fn private(&mut self, params: &vte::Params, action: char) {
        match action {
            'J' => self.display(single(params, 0), false, params),
            'K' => self.line(single(params, 0), params),
            'h' => self.toggle(params, true),
            'l' => self.toggle(params, false),
            _ => self.fallback(params, b"?", action),
        }
    }

    pub(super) fn fallback(&mut self, params: &vte::Params, intermediates: &[u8], action: char) {
        let groups: Vec<&[u16]> = params.iter().collect();
        let grid = self.core.grid();
        let posture = Posture {
            extent: grid.buffer.extent,
            cursor: grid.cursor,
            alternate: self.core.modes.alternate,
        };
        let sequence = Sequence {
            prefix: (
                intermediates.first().copied(),
                intermediates.get(1).copied(),
            ),
            groups: &groups,
            action,
        };
        self.core.events.respond(posture, sequence);
    }
}

fn first(params: &vte::Params) -> Option<u16> {
    params
        .iter()
        .next()
        .and_then(|group| group.first().copied())
}

fn single(params: &vte::Params, default: u16) -> u16 {
    let value = first(params).unwrap_or(0);
    if value == 0 { default } else { value }
}

fn pair(params: &vte::Params, first: u16, second: u16) -> (u16, u16) {
    let mut iter = params.iter();
    let one = iter
        .next()
        .and_then(|group| group.first().copied())
        .unwrap_or(0);
    let two = iter
        .next()
        .and_then(|group| group.first().copied())
        .unwrap_or(0);
    (
        if one == 0 { first } else { one },
        if two == 0 { second } else { two },
    )
}
