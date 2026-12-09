use std::sync::Arc;

const PARAMS: usize = 256;
const URI: usize = 2048;
const LIMIT: usize = 2 + PARAMS + 1 + URI;
const METADATA: usize = 1024;

pub fn hyperlink(uri: &str) -> bool {
    let tail = uri
        .strip_prefix("http://")
        .or_else(|| uri.strip_prefix("https://"));
    tail.is_some_and(|tail| !tail.is_empty()) && uri.len() <= URI && printable(uri.as_bytes())
}

pub(crate) enum Outcome {
    Link(Option<Arc<str>>),
    Rejected,
    Aborted,
    Silent,
    Unsupported,
}

#[derive(Default)]
pub(crate) struct Osc {
    buffer: Vec<u8>,
    tainted: bool,
}

impl Osc {
    pub fn clear(&mut self) {
        self.buffer.clear();
        self.tainted = false;
    }

    pub fn push(&mut self, byte: u8) {
        if matches!(byte, 0x00..=0x06 | 0x08..=0x17 | 0x19 | 0x1c..=0x1f) {
            self.tainted = true;
            return;
        }
        if self.buffer.len() < LIMIT {
            self.buffer.push(byte);
        } else {
            self.tainted = true;
        }
    }

    pub fn candidate(&self) -> bool {
        self.buffer == b"8" || self.buffer.starts_with(b"8;")
    }

    pub fn finish(&mut self, broken: bool) -> Outcome {
        let outcome = if self.candidate() {
            if broken {
                Outcome::Aborted
            } else {
                decode(&self.buffer, self.tainted)
            }
        } else if broken || (!self.tainted && metadata(&self.buffer)) {
            Outcome::Silent
        } else {
            Outcome::Unsupported
        };
        self.clear();
        outcome
    }
}

fn decode(bytes: &[u8], tainted: bool) -> Outcome {
    if tainted {
        return Outcome::Rejected;
    }
    let Some(rest) = bytes.strip_prefix(b"8;") else {
        return Outcome::Rejected;
    };
    let Some(split) = rest.iter().position(|byte| *byte == b';') else {
        return Outcome::Rejected;
    };
    let (params, tail) = rest.split_at(split);
    let uri = &tail[1..];
    if params.len() > PARAMS || !printable(params) {
        return Outcome::Rejected;
    }
    if uri.is_empty() {
        return Outcome::Link(None);
    }
    match std::str::from_utf8(uri) {
        Ok(value) if hyperlink(value) => Outcome::Link(Some(Arc::from(value))),
        _ => Outcome::Rejected,
    }
}

fn metadata(bytes: &[u8]) -> bool {
    if bytes.len() > METADATA {
        return false;
    }
    let Some(rest) = bytes
        .strip_prefix(b"0;")
        .or_else(|| bytes.strip_prefix(b"1;"))
        .or_else(|| bytes.strip_prefix(b"2;"))
    else {
        return false;
    };
    !rest.contains(&b';')
}

fn printable(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|byte| (0x21..=0x7e).contains(byte) && *byte != b'\\')
}
