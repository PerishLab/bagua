use crate::Failure;
use terminal::{Cursor, Encoding, Extent, Modes, Point, Tracking};
use workspace::{Geometry, Id};

use super::super::{FRAME, Fault};

pub(super) struct Writer<'a>(pub &'a mut Vec<u8>);

impl Writer<'_> {
    pub fn byte(&mut self, value: u8) {
        self.0.push(value);
    }

    pub fn short(&mut self, value: u16) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    pub fn word(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    pub fn long(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    pub fn signed(&mut self, value: i32) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    pub fn raw(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    pub fn text(&mut self, value: &str) -> Result<(), Failure> {
        let length = u32::try_from(value.len()).map_err(|_| Failure::Payload)?;
        self.word(length);
        self.raw(value.as_bytes());
        Ok(())
    }

    pub fn bits(&mut self, flags: &[bool]) {
        for chunk in flags.chunks(8) {
            let mut packed = 0_u8;
            for (index, &active) in chunk.iter().enumerate() {
                if active {
                    packed |= 1_u8 << index;
                }
            }
            self.byte(packed);
        }
    }

    pub fn identity(&mut self, id: Id) {
        self.long(id.value());
    }

    pub fn extent(&mut self, extent: Extent) {
        self.short(extent.width());
        self.short(extent.height());
    }

    pub fn geometry(&mut self, geometry: Geometry) {
        self.short(geometry.columns());
        self.short(geometry.rows());
    }

    pub fn cursor(&mut self, cursor: Cursor) {
        self.short(cursor.position.x);
        self.short(cursor.position.y);
        let flags = u8::from(cursor.visible) | (u8::from(cursor.pending) << 1);
        self.byte(flags);
    }

    pub fn modes(&mut self, modes: Modes) {
        self.byte(modes.keyboard);
        let flags = u8::from(modes.cursor)
            | (u8::from(modes.numeric) << 1)
            | (u8::from(modes.paste) << 2)
            | (u8::from(modes.alternate) << 3);
        self.byte(flags);
        let tracking = match modes.tracking {
            Tracking::Disabled => 0,
            Tracking::Press => 1,
            Tracking::Button => 2,
            Tracking::Drag => 3,
            Tracking::Motion => 4,
        };
        self.byte(tracking);
        let encoding = match modes.encoding {
            Encoding::Legacy => 0,
            Encoding::Utf8 => 1,
            Encoding::Sgr => 2,
        };
        self.byte(encoding);
    }

    pub fn fault(&mut self, fault: &Fault) -> Result<(), Failure> {
        self.text(&fault.code)?;
        self.text(&fault.message)
    }
}

pub(super) struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    pub fn rest(&self) -> &'a [u8] {
        self.bytes
    }

    pub fn finish(&self) -> Result<(), Failure> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(Failure::Payload)
        }
    }

    pub fn slice(&mut self, count: usize) -> Result<&'a [u8], Failure> {
        if self.bytes.len() < count {
            return Err(Failure::Payload);
        }
        let (head, tail) = self.bytes.split_at(count);
        self.bytes = tail;
        Ok(head)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], Failure> {
        let slice = self.slice(N)?;
        slice.try_into().map_err(|_| Failure::Payload)
    }

    pub fn byte(&mut self) -> Result<u8, Failure> {
        Ok(self.array::<1>()?[0])
    }

    pub fn short(&mut self) -> Result<u16, Failure> {
        Ok(u16::from_be_bytes(self.array::<2>()?))
    }

    pub fn word(&mut self) -> Result<u32, Failure> {
        Ok(u32::from_be_bytes(self.array::<4>()?))
    }

    pub fn long(&mut self) -> Result<u64, Failure> {
        Ok(u64::from_be_bytes(self.array::<8>()?))
    }

    pub fn signed(&mut self) -> Result<i32, Failure> {
        Ok(i32::from_be_bytes(self.array::<4>()?))
    }

    pub fn text(&mut self, limit: usize) -> Result<String, Failure> {
        let count = usize::try_from(self.word()?).map_err(|_| Failure::Payload)?;
        if count > limit {
            return Err(Failure::Payload);
        }
        let raw = self.slice(count)?;
        let value = std::str::from_utf8(raw).map_err(|_| Failure::Payload)?;
        Ok(value.to_owned())
    }

    pub fn bits(&mut self, count: usize) -> Result<Vec<bool>, Failure> {
        let needed = count.div_ceil(8);
        let raw = self.slice(needed)?;
        let mut out = Vec::with_capacity(count);
        for (index, &packed) in raw.iter().enumerate() {
            let valid = (count - index * 8).min(8);
            if valid < 8 && (packed >> valid) != 0 {
                return Err(Failure::Payload);
            }
            for bit in 0..valid {
                out.push((packed & (1_u8 << bit)) != 0);
            }
        }
        Ok(out)
    }

    pub fn identity(&mut self) -> Result<Id, Failure> {
        Id::new(self.long()?).ok_or(Failure::Payload)
    }

    pub fn extent(&mut self) -> Result<Extent, Failure> {
        Extent::new(self.short()?, self.short()?).ok_or(Failure::Payload)
    }

    pub fn geometry(&mut self) -> Result<Geometry, Failure> {
        Geometry::new(self.short()?, self.short()?).ok_or(Failure::Payload)
    }

    pub fn cursor(&mut self) -> Result<Cursor, Failure> {
        let x = self.short()?;
        let y = self.short()?;
        let flags = self.byte()?;
        if flags > 3 {
            return Err(Failure::Payload);
        }
        Ok(Cursor {
            position: Point { x, y },
            visible: (flags & 1) != 0,
            pending: (flags & 2) != 0,
        })
    }

    pub fn modes(&mut self) -> Result<Modes, Failure> {
        let keyboard = self.byte()?;
        let flags = self.byte()?;
        if flags > 15 {
            return Err(Failure::Payload);
        }
        let tracking = match self.byte()? {
            0 => Tracking::Disabled,
            1 => Tracking::Press,
            2 => Tracking::Button,
            3 => Tracking::Drag,
            4 => Tracking::Motion,
            _ => return Err(Failure::Payload),
        };
        let encoding = match self.byte()? {
            0 => Encoding::Legacy,
            1 => Encoding::Utf8,
            2 => Encoding::Sgr,
            _ => return Err(Failure::Payload),
        };
        Ok(Modes {
            keyboard,
            cursor: (flags & 1) != 0,
            numeric: (flags & 2) != 0,
            paste: (flags & 4) != 0,
            alternate: (flags & 8) != 0,
            tracking,
            encoding,
        })
    }

    pub fn fault(&mut self) -> Result<Fault, Failure> {
        Ok(Fault {
            code: self.text(FRAME)?,
            message: self.text(FRAME)?,
        })
    }
}
