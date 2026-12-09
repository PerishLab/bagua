use std::borrow::Borrow;
use std::fmt;
use std::ops::Deref;

pub const INLINE: usize = 22;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Text {
    bytes: [u8; INLINE],
    used: u8,
}

impl Text {
    pub const fn new() -> Self {
        Self {
            bytes: [0; INLINE],
            used: 0,
        }
    }

    pub const fn ascii(byte: u8) -> Self {
        if !byte.is_ascii() {
            return Self::new();
        }
        let mut bytes = [0; INLINE];
        bytes[0] = byte;
        Self { bytes, used: 1 }
    }

    pub fn slice(bytes: &[u8]) -> Self {
        let Ok(value) = std::str::from_utf8(bytes) else {
            return Self::new();
        };
        Self::from(value)
    }

    pub fn view(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.used)]).unwrap_or("")
    }

    pub fn clear(&mut self) {
        self.bytes = [0; INLINE];
        self.used = 0;
    }

    pub fn set(&mut self, value: char) {
        self.bytes = [0; INLINE];
        let encoded = value.encode_utf8(&mut self.bytes);
        self.used = encoded.len() as u8;
    }

    pub fn push(&mut self, value: char) -> bool {
        let used = usize::from(self.used);
        let need = value.len_utf8();
        if used + need > INLINE {
            return false;
        }
        value.encode_utf8(&mut self.bytes[used..]);
        self.used += need as u8;
        true
    }
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.view()
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        self.view()
    }
}

impl Borrow<str> for Text {
    fn borrow(&self) -> &str {
        self.view()
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.view().fmt(formatter)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.view().fmt(formatter)
    }
}

impl From<char> for Text {
    fn from(value: char) -> Self {
        let mut text = Self::new();
        text.set(value);
        text
    }
}

impl From<&str> for Text {
    fn from(value: &str) -> Self {
        let mut end = value.len().min(INLINE);
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        let mut bytes = [0; INLINE];
        bytes[..end].copy_from_slice(&value.as_bytes()[..end]);
        Self {
            bytes,
            used: end as u8,
        }
    }
}

impl From<String> for Text {
    fn from(value: String) -> Self {
        Self::from(value.as_str())
    }
}

impl From<Text> for String {
    fn from(value: Text) -> Self {
        value.view().to_owned()
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.view() == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.view() == *other
    }
}

impl PartialEq<String> for Text {
    fn eq(&self, other: &String) -> bool {
        self.view() == other.as_str()
    }
}

impl serde::Serialize for Text {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.view())
    }
}

impl<'de> serde::Deserialize<'de> for Text {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Reader;

        impl serde::de::Visitor<'_> for Reader {
            type Value = Text;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("cell text within inline limit")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                if value.len() > INLINE {
                    return Err(E::custom("cell text exceeds inline limit"));
                }
                Ok(Text::from(value))
            }
        }

        deserializer.deserialize_str(Reader)
    }
}
