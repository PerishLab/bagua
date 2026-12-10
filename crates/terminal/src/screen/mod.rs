pub(crate) mod buffer;
pub(crate) mod row;
pub(crate) mod snapshot;
mod style;
mod text;

use std::num::NonZeroU8;

pub use snapshot::Snapshot;
pub use style::Style;
pub use text::{INLINE, Text};

#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default,
)]
pub enum Color {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cell {
    pub text: Text,
    pub width: u8,
    pub style: Style,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<NonZeroU8>,
}

const _: () = assert!(std::mem::size_of::<Cell>() == 32);
const _: () = assert!(std::mem::align_of::<Cell>() == 1);

impl Default for Cell {
    fn default() -> Self {
        Self::new()
    }
}

impl Cell {
    pub const fn new() -> Self {
        Self {
            text: Text::new(),
            width: 1,
            style: Style::new(),
            link: None,
        }
    }

    pub fn blank(&self) -> bool {
        self.width == 1 && self.text.is_empty() && self.style == Style::new()
    }

    pub fn occupied(&self) -> bool {
        let glyph = !self.text.is_empty() && self.text != " ";
        glyph || self.style != Style::new() || self.link.is_some()
    }

    pub fn erase(&mut self, style: Style) {
        self.text.clear();
        self.width = 1;
        self.style = style;
        self.link = None;
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tracking {
    #[default]
    #[serde(rename = "Off")]
    Disabled,
    Press,
    Button,
    Drag,
    Motion,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Legacy,
    Utf8,
    Sgr,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Modes {
    pub keyboard: u8,
    pub cursor: bool,
    #[serde(rename = "keypad")]
    pub numeric: bool,
    pub paste: bool,
    pub alternate: bool,
    pub tracking: Tracking,
    pub encoding: Encoding,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub position: crate::Point,
    pub visible: bool,
    pub pending: bool,
}
