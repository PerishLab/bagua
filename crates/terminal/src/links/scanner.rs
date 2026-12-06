use std::sync::Arc;

const PARAMS: usize = 256;
const URI: usize = 2048;
const LIMIT: usize = 2 + PARAMS + 1 + URI;

pub fn hyperlink(uri: &str) -> bool {
    let tail = uri
        .strip_prefix("http://")
        .or_else(|| uri.strip_prefix("https://"));
    tail.is_some_and(|tail| !tail.is_empty()) && uri.len() <= URI && printable(uri.as_bytes())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Token {
    Print(char),
    Control(u8),
    Escape(u8),
    Csi {
        prefix: Option<u8>,
        params: [u16; 8],
        count: usize,
        action: u8,
    },
    Link {
        uri: Option<Arc<str>>,
        delta: i8,
    },
    Adjust(i8),
}

#[derive(Clone, Default)]
enum State {
    #[default]
    Ground,
    Escape,
    Collect,
    Entry,
    Param,
    Discard,
    Osc,
    Closing(Option<Option<Arc<str>>>),
    Ignored,
}

#[derive(Clone, Default)]
pub(super) struct Scanner {
    state: State,
    utf8: [u8; 4],
    used: u8,
    prefix: Option<u8>,
    params: [u16; 8],
    count: usize,
    current: u16,
    osc: Vec<u8>,
    tainted: bool,
}

impl Scanner {
    pub fn step(&mut self, byte: u8, out: &mut [Option<Token>; 2]) {
        *out = [None, None];
        if self.used > 0 && self.partial(byte, out) {
            return;
        }
        if let State::Closing(pending) = &mut self.state {
            let pending = pending.take();
            self.state = State::Ground;
            match (pending, byte) {
                (Some(uri), b'\\') => {
                    out[0] = Some(Token::Link { uri, delta: -1 });
                    return;
                }
                (None, b'\\') => {
                    out[0] = Some(Token::Adjust(-1));
                    return;
                }
                (Some(_), _) => {
                    let mut next = [None, None];
                    self.escape(byte, &mut next);
                    out[0] = Some(Token::Link {
                        uri: None,
                        delta: 1,
                    });
                    out[1] = next[0].take();
                    return;
                }
                (None, _) => self.state = State::Escape,
            }
        }
        match self.state {
            State::Ground => self.ground(byte, out),
            State::Escape => self.escape(byte, out),
            State::Collect => self.collect(byte, out),
            State::Entry | State::Param | State::Discard => self.csi(byte, out),
            State::Osc => self.osc(byte, out),
            State::Ignored => self.ignored(byte),
            State::Closing(_) => {}
        }
    }

    fn ground(&mut self, byte: u8, out: &mut [Option<Token>; 2]) {
        match byte {
            0x1b => self.state = State::Escape,
            0x00..=0x1a | 0x1c..=0x1f => out[0] = Some(Token::Control(byte)),
            0x20..=0x7e => out[0] = Some(Token::Print(byte as char)),
            0xc2..=0xf4 => {
                self.utf8[0] = byte;
                self.used = 1;
            }
            _ => {}
        }
    }

    fn partial(&mut self, byte: u8, out: &mut [Option<Token>; 2]) -> bool {
        let used = usize::from(self.used);
        self.utf8[used] = byte;
        let text = std::str::from_utf8(&self.utf8[..=used]);
        if text.is_err_and(|error| error.error_len().is_none()) {
            self.used += 1;
            return true;
        }
        self.used = 0;
        out[0] = text
            .ok()
            .and_then(|text| text.chars().next())
            .map(Token::Print);
        out[0].is_some()
    }

    fn escape(&mut self, byte: u8, out: &mut [Option<Token>; 2]) {
        match byte {
            0x00..=0x17 | 0x19 | 0x1c..=0x1f => out[0] = Some(Token::Control(byte)),
            0x18 | 0x1a => self.state = State::Ground,
            0x1b => {}
            0x20..=0x2f => self.state = State::Collect,
            b'[' => {
                self.prefix = None;
                self.params = [0; 8];
                self.count = 0;
                self.current = 0;
                self.state = State::Entry;
            }
            b']' => {
                self.osc.clear();
                self.tainted = false;
                self.state = State::Osc;
            }
            b'P' | b'X' | b'^' | b'_' => self.state = State::Ignored,
            0x30..=0x7e => {
                out[0] = Some(Token::Escape(byte));
                self.state = State::Ground;
            }
            _ => {}
        }
    }

    fn collect(&mut self, byte: u8, out: &mut [Option<Token>; 2]) {
        match byte {
            0x00..=0x17 | 0x19 | 0x1c..=0x1f => out[0] = Some(Token::Control(byte)),
            0x18 | 0x1a | 0x30..=0x7e => self.state = State::Ground,
            0x1b => self.state = State::Escape,
            _ => {}
        }
    }

    fn csi(&mut self, byte: u8, out: &mut [Option<Token>; 2]) {
        match byte {
            0x00..=0x17 | 0x19 | 0x1c..=0x1f => out[0] = Some(Token::Control(byte)),
            0x18 | 0x1a => self.state = State::Ground,
            0x1b => self.state = State::Escape,
            0x7f => {}
            0x3c..=0x3f if matches!(self.state, State::Entry) => {
                self.prefix = Some(byte);
                self.state = State::Param;
            }
            0x30..=0x39 if matches!(self.state, State::Entry | State::Param) => {
                self.current = self
                    .current
                    .saturating_mul(10)
                    .saturating_add(u16::from(byte - b'0'));
                self.state = State::Param;
            }
            b';' if matches!(self.state, State::Entry | State::Param) => {
                if self.count < self.params.len() {
                    self.params[self.count] = self.current;
                    self.count += 1;
                }
                self.current = 0;
                self.state = State::Param;
            }
            0x20..=0x2f | 0x3a..=0x3f => self.state = State::Discard,
            0x40..=0x7e => {
                if matches!(self.state, State::Entry | State::Param) {
                    if self.count < self.params.len() {
                        self.params[self.count] = self.current;
                        self.count += 1;
                    }
                    out[0] = Some(Token::Csi {
                        prefix: self.prefix,
                        params: self.params,
                        count: self.count,
                        action: byte,
                    });
                }
                self.state = State::Ground;
            }
            _ => self.state = State::Discard,
        }
    }

    fn osc(&mut self, byte: u8, out: &mut [Option<Token>; 2]) {
        match byte {
            0x07 | 0x18 | 0x1a | 0x1b => self.finish(byte, &mut out[0]),
            0x00..=0x06 | 0x08..=0x17 | 0x19 | 0x1c..=0x1f => self.tainted = true,
            _ if self.osc.len() < 2 || self.osc.starts_with(b"8;") => {
                if self.osc.len() < LIMIT {
                    self.osc.push(byte);
                } else {
                    self.tainted = true;
                }
            }
            _ => {}
        }
    }

    fn finish(&mut self, byte: u8, out: &mut Option<Token>) {
        let broken = matches!(byte, 0x18 | 0x1a);
        let decoded = decode(&self.osc, self.tainted || broken);
        self.osc.clear();
        self.state = State::Ground;
        if byte == 0x1b {
            self.state = match decoded {
                Decoded::Valid(uri) => {
                    *out = Some(Token::Adjust(-1));
                    self.state = State::Closing(Some(uri));
                    return;
                }
                Decoded::Invalid => State::Closing(None),
                Decoded::Other => State::Escape,
            };
        }
        *out = match decoded {
            Decoded::Valid(uri) => Some(Token::Link { uri, delta: -1 }),
            Decoded::Invalid => Some(Token::Link {
                uri: None,
                delta: -i8::from(broken),
            }),
            Decoded::Other => None,
        };
    }

    fn ignored(&mut self, byte: u8) {
        match byte {
            0x18 | 0x1a => self.state = State::Ground,
            0x1b => self.state = State::Escape,
            _ => {}
        }
    }
}

enum Decoded {
    Valid(Option<Arc<str>>),
    Invalid,
    Other,
}

fn candidate(bytes: &[u8]) -> bool {
    bytes == b"8" || bytes.starts_with(b"8;")
}

fn decode(bytes: &[u8], tainted: bool) -> Decoded {
    if !candidate(bytes) {
        return Decoded::Other;
    }
    let Some(rest) = (!tainted).then(|| bytes.strip_prefix(b"8;")).flatten() else {
        return Decoded::Invalid;
    };
    let Some(split) = rest.iter().position(|byte| *byte == b';') else {
        return Decoded::Invalid;
    };
    let (params, tail) = rest.split_at(split);
    let uri = &tail[1..];
    if params.len() > PARAMS || !printable(params) {
        return Decoded::Invalid;
    }
    if uri.is_empty() {
        return Decoded::Valid(None);
    }
    match std::str::from_utf8(uri) {
        Ok(value) if hyperlink(value) => Decoded::Valid(Some(Arc::from(value))),
        _ => Decoded::Invalid,
    }
}

fn printable(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|byte| (0x21..=0x7e).contains(byte) && *byte != b'\\')
}
