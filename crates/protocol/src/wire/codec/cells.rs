use std::num::NonZeroU8;

use crate::Failure;
use terminal::{Cell, Color, INLINE, Style, Text};

use super::reader::{Reader, Writer};

const STAMP: u8 = 0xff;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Brush {
    style: Style,
    link: Option<NonZeroU8>,
}

impl Brush {
    fn of(cell: &Cell) -> Self {
        Self {
            style: cell.style,
            link: cell.link,
        }
    }

    fn matches(self, cell: &Cell) -> bool {
        cell.style == self.style && cell.link == self.link
    }
}

impl Writer<'_> {
    pub(super) fn cells(&mut self, cells: &[Cell]) {
        let mut brush = Brush::default();
        let mut index = 0;
        while index < cells.len() {
            let current = Brush::of(&cells[index]);
            if current != brush {
                self.byte(STAMP);
                self.stamp(current);
                brush = current;
            }
            index += self.emit(&cells[index..], brush);
        }
    }

    fn emit(&mut self, slice: &[Cell], brush: Brush) -> usize {
        let first = &slice[0];
        if empty(first, brush) {
            let run = slice
                .iter()
                .take(126)
                .take_while(|cell| empty(cell, brush))
                .count();
            self.byte(0x80 | (run as u8));
            return run;
        }
        if ascii(first, brush) {
            let run = slice
                .iter()
                .take(63)
                .take_while(|cell| ascii(cell, brush))
                .count();
            self.byte(0x40 | (run as u8));
            for cell in &slice[..run] {
                self.byte(cell.text.as_bytes()[0]);
            }
            return run;
        }
        if wide(slice, brush) {
            let raw = first.text.as_bytes();
            self.byte(0x20 + (raw.len() as u8));
            self.raw(raw);
            return 2;
        }
        let raw = first.text.as_bytes();
        self.byte(0x01);
        self.byte(first.width);
        self.byte(raw.len() as u8);
        self.raw(raw);
        1
    }

    fn stamp(&mut self, brush: Brush) {
        let front = brush.style.foreground();
        let back = brush.style.background();
        let mask = u8::from(brush.style.bold())
            | (u8::from(brush.style.dim()) << 1)
            | (u8::from(brush.style.italic()) << 2)
            | (u8::from(brush.style.underline()) << 3)
            | (u8::from(brush.style.inverse()) << 4)
            | (u8::from(brush.link.is_some()) << 5)
            | (u8::from(front != Color::Default) << 6)
            | (u8::from(back != Color::Default) << 7);
        self.byte(mask);
        if let Some(slot) = brush.link {
            self.byte(slot.get());
        }
        if front != Color::Default {
            self.tint(front);
        }
        if back != Color::Default {
            self.tint(back);
        }
    }

    fn tint(&mut self, color: Color) {
        match color {
            Color::Default => self.byte(0),
            Color::Indexed(index) => {
                self.byte(1);
                self.byte(index);
            }
            Color::Rgb(red, green, blue) => {
                self.byte(2);
                self.byte(red);
                self.byte(green);
                self.byte(blue);
            }
        }
    }
}

fn empty(cell: &Cell, brush: Brush) -> bool {
    brush.matches(cell) && cell.width == 1 && cell.text.is_empty()
}

fn ascii(cell: &Cell, brush: Brush) -> bool {
    brush.matches(cell) && cell.width == 1 && cell.text.len() == 1
}

fn wide(slice: &[Cell], brush: Brush) -> bool {
    if slice.len() < 2 || slice[0].width != 2 || slice[0].text.is_empty() {
        return false;
    }
    let second = &slice[1];
    brush.matches(second) && second.width == 0 && second.text.is_empty()
}

impl Reader<'_> {
    pub(super) fn cells(&mut self, expected: usize) -> Result<Vec<Cell>, Failure> {
        if expected > self.rest().len().saturating_mul(126) {
            return Err(Failure::Payload);
        }
        let mut brush = Brush::default();
        let initial = expected
            .min(self.rest().len().saturating_mul(2))
            .min(16_384);
        let mut cells = Vec::with_capacity(initial);
        while cells.len() < expected {
            let mut tag = self.byte()?;
            if tag == STAMP {
                brush = self.unstamp()?;
                tag = self.byte()?;
                if tag == STAMP {
                    return Err(Failure::Payload);
                }
            }
            self.step(tag, brush, &mut cells)?;
            if cells.len() > expected {
                return Err(Failure::Payload);
            }
        }
        Ok(cells)
    }

    fn step(&mut self, tag: u8, brush: Brush, cells: &mut Vec<Cell>) -> Result<(), Failure> {
        match tag {
            0x81..=0xfe => {
                let count = usize::from(tag & 0x7f);
                let blank = Cell {
                    text: Text::new(),
                    width: 1,
                    style: brush.style,
                    link: brush.link,
                };
                cells.extend(std::iter::repeat_n(blank, count));
            }
            0x41..=0x7f => {
                let count = usize::from(tag & 0x3f);
                for &byte in self.slice(count)? {
                    if !byte.is_ascii() {
                        return Err(Failure::Payload);
                    }
                    cells.push(Cell {
                        text: Text::ascii(byte),
                        width: 1,
                        style: brush.style,
                        link: brush.link,
                    });
                }
            }
            0x21..=0x36 => {
                let text = self.glyph(usize::from(tag - 0x20))?;
                cells.push(Cell {
                    text,
                    width: 2,
                    style: brush.style,
                    link: brush.link,
                });
                cells.push(Cell {
                    text: Text::new(),
                    width: 0,
                    style: brush.style,
                    link: brush.link,
                });
            }
            0x01 => {
                let width = self.byte()?;
                let length = usize::from(self.byte()?);
                let text = self.glyph(length)?;
                cells.push(Cell {
                    text,
                    width,
                    style: brush.style,
                    link: brush.link,
                });
            }
            _ => return Err(Failure::Payload),
        }
        Ok(())
    }

    fn glyph(&mut self, length: usize) -> Result<Text, Failure> {
        if length > INLINE {
            return Err(Failure::Payload);
        }
        let raw = self.slice(length)?;
        let valid = std::str::from_utf8(raw).map_err(|_| Failure::Payload)?;
        Ok(Text::from(valid))
    }

    fn unstamp(&mut self) -> Result<Brush, Failure> {
        let mask = self.byte()?;
        let link = if (mask & (1 << 5)) != 0 {
            Some(NonZeroU8::new(self.byte()?).ok_or(Failure::Payload)?)
        } else {
            None
        };
        let front = if (mask & (1 << 6)) != 0 {
            self.untint()?
        } else {
            Color::Default
        };
        let back = if (mask & (1 << 7)) != 0 {
            self.untint()?
        } else {
            Color::Default
        };
        let mut style = Style::with(front, back);
        style.emphasize((mask & 1) != 0);
        style.mute((mask & 2) != 0);
        style.slant((mask & 4) != 0);
        style.score((mask & 8) != 0);
        style.invert((mask & 16) != 0);
        Ok(Brush { style, link })
    }

    fn untint(&mut self) -> Result<Color, Failure> {
        match self.byte()? {
            1 => Ok(Color::Indexed(self.byte()?)),
            2 => Ok(Color::Rgb(self.byte()?, self.byte()?, self.byte()?)),
            _ => Err(Failure::Payload),
        }
    }
}
