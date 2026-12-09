use std::fmt;

use crate::Color;

const BOLD: u8 = 1 << 0;
const DIM: u8 = 1 << 1;
const ITALIC: u8 = 1 << 2;
const UNDERLINE: u8 = 1 << 3;
const INVERSE: u8 = 1 << 4;
const DIRECT: u8 = 1 << 5;
const BACKDROP: u8 = 1 << 6;
const INTENSITY: u8 = BOLD | DIM;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Style {
    front: [u8; 3],
    back: [u8; 3],
    flags: u8,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Wire {
    foreground: Color,
    background: Color,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    inverse: bool,
}

impl Style {
    pub const fn new() -> Self {
        Self {
            front: [0; 3],
            back: [0; 3],
            flags: 0,
        }
    }

    pub fn with(foreground: Color, background: Color) -> Self {
        let mut style = Self::new();
        style.paint(foreground);
        style.shade(background);
        style
    }

    pub fn foreground(self) -> Color {
        unpack(self.front, self.flags & DIRECT != 0)
    }

    pub fn background(self) -> Color {
        unpack(self.back, self.flags & BACKDROP != 0)
    }

    pub const fn bold(self) -> bool {
        self.flags & BOLD != 0
    }

    pub const fn dim(self) -> bool {
        self.flags & DIM != 0
    }

    pub const fn italic(self) -> bool {
        self.flags & ITALIC != 0
    }

    pub const fn underline(self) -> bool {
        self.flags & UNDERLINE != 0
    }

    pub const fn inverse(self) -> bool {
        self.flags & INVERSE != 0
    }

    pub fn paint(&mut self, color: Color) {
        let (bytes, direct) = pack(color);
        self.front = bytes;
        self.mark(DIRECT, direct);
    }

    pub fn shade(&mut self, color: Color) {
        let (bytes, direct) = pack(color);
        self.back = bytes;
        self.mark(BACKDROP, direct);
    }

    pub fn strengthen(&mut self) {
        self.flags = (self.flags & !INTENSITY) | BOLD;
    }

    pub fn soften(&mut self) {
        self.flags = (self.flags & !INTENSITY) | DIM;
    }

    pub fn normalize(&mut self) {
        self.flags &= !INTENSITY;
    }

    pub fn emphasize(&mut self, active: bool) {
        self.mark(BOLD, active);
    }

    pub fn mute(&mut self, active: bool) {
        self.mark(DIM, active);
    }

    pub fn slant(&mut self, active: bool) {
        self.mark(ITALIC, active);
    }

    pub fn score(&mut self, active: bool) {
        self.mark(UNDERLINE, active);
    }

    pub fn invert(&mut self, active: bool) {
        self.mark(INVERSE, active);
    }

    pub fn flip(&mut self) {
        self.flags ^= INVERSE;
    }

    fn mark(&mut self, mask: u8, active: bool) {
        if active {
            self.flags |= mask;
        } else {
            self.flags &= !mask;
        }
    }
}

fn pack(color: Color) -> ([u8; 3], bool) {
    match color {
        Color::Default => ([0, 0, 0], false),
        Color::Indexed(index) => ([1, index, 0], false),
        Color::Rgb(red, green, blue) => ([red, green, blue], true),
    }
}

fn unpack(bytes: [u8; 3], direct: bool) -> Color {
    if direct {
        Color::Rgb(bytes[0], bytes[1], bytes[2])
    } else if bytes[0] == 1 {
        Color::Indexed(bytes[1])
    } else {
        Color::Default
    }
}

impl fmt::Debug for Style {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Style")
            .field("foreground", &self.foreground())
            .field("background", &self.background())
            .field("bold", &self.bold())
            .field("dim", &self.dim())
            .field("italic", &self.italic())
            .field("underline", &self.underline())
            .field("inverse", &self.inverse())
            .finish()
    }
}

impl serde::Serialize for Style {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        Wire {
            foreground: self.foreground(),
            background: self.background(),
            bold: self.bold(),
            dim: self.dim(),
            italic: self.italic(),
            underline: self.underline(),
            inverse: self.inverse(),
        }
        .serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for Style {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = Wire::deserialize(deserializer)?;
        let mut style = Self::with(wire.foreground, wire.background);
        style.emphasize(wire.bold);
        style.mute(wire.dim);
        style.slant(wire.italic);
        style.score(wire.underline);
        style.invert(wire.inverse);
        Ok(style)
    }
}
