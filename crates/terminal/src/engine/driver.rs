use crate::links::Osc;

use super::perform::Performer;

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Idle,
    Escape,
    Osc,
    Closing,
}

#[derive(Default)]
pub(crate) struct Driver {
    parser: vte::Parser,
    phase: Phase,
    osc: Osc,
    ground: bool,
}

impl Driver {
    pub fn new() -> Self {
        Self {
            ground: true,
            ..Self::default()
        }
    }

    pub fn process(&mut self, performer: &mut Performer<'_>, mut bytes: &[u8]) {
        performer.escaped = !self.ground;
        while !bytes.is_empty() {
            match self.phase {
                Phase::Idle => bytes = self.idle(performer, bytes),
                Phase::Escape => bytes = self.escape(performer, bytes),
                Phase::Osc => bytes = self.osc(performer, bytes),
                Phase::Closing => bytes = self.closing(performer, bytes),
            }
        }
    }

    fn idle<'a>(&mut self, performer: &mut Performer<'_>, mut bytes: &'a [u8]) -> &'a [u8] {
        if self.ground {
            while !bytes.is_empty() {
                let plain = bytes
                    .iter()
                    .take_while(|&&byte| (0x20..=0x7e).contains(&byte))
                    .count();
                if plain > 0 {
                    performer.ascii(&bytes[..plain]);
                    bytes = &bytes[plain..];
                    continue;
                }
                match bytes.first().copied() {
                    Some(b'\r') => {
                        performer.control(b'\r');
                        bytes = &bytes[1..];
                    }
                    Some(b'\n') => {
                        performer.control(b'\n');
                        bytes = &bytes[1..];
                    }
                    _ => break,
                }
            }
            if bytes.is_empty() {
                return bytes;
            }
        }
        let split = bytes
            .iter()
            .position(|&byte| byte == 0x1b)
            .unwrap_or(bytes.len());
        if split > 0 {
            let mut chunk = &bytes[..split];
            if !self.ground {
                chunk = self.step(performer, chunk);
            }
            if !chunk.is_empty() {
                self.parser.advance(performer, chunk);
            }
            let tail = &bytes[..split];
            self.ground = !performer.escaped && complete(tail);
            bytes = &bytes[split..];
        }
        if bytes.first() == Some(&0x1b) {
            performer.escaped = true;
            self.ground = false;
            self.parser.advance(performer, &[0x1b]);
            self.phase = Phase::Escape;
            bytes = &bytes[1..];
        }
        bytes
    }

    fn escape<'a>(&mut self, performer: &mut Performer<'_>, bytes: &'a [u8]) -> &'a [u8] {
        match bytes[0] {
            b']' => {
                self.parser = vte::Parser::new();
                performer.escaped = false;
                self.ground = false;
                self.osc.clear();
                self.phase = Phase::Osc;
                &bytes[1..]
            }
            0x00..=0x17 | 0x19 | 0x1b | 0x1c..=0x1f | 0x7f..=0xff => {
                self.parser.advance(performer, &bytes[..1]);
                &bytes[1..]
            }
            _ => {
                self.phase = Phase::Idle;
                bytes
            }
        }
    }

    fn osc<'a>(&mut self, performer: &mut Performer<'_>, bytes: &'a [u8]) -> &'a [u8] {
        for (index, &byte) in bytes.iter().enumerate() {
            match byte {
                0x07 => {
                    let outcome = self.osc.finish(false);
                    performer.outcome(outcome, false);
                    self.phase = Phase::Idle;
                    self.ground = true;
                    performer.escaped = false;
                    return &bytes[index + 1..];
                }
                0x18 | 0x1a => {
                    let outcome = self.osc.finish(true);
                    performer.outcome(outcome, false);
                    self.phase = Phase::Idle;
                    self.ground = true;
                    performer.escaped = false;
                    return &bytes[index + 1..];
                }
                0x1b => {
                    self.phase = Phase::Closing;
                    return &bytes[index + 1..];
                }
                _ => self.osc.push(byte),
            }
        }
        &[]
    }

    fn closing<'a>(&mut self, performer: &mut Performer<'_>, bytes: &'a [u8]) -> &'a [u8] {
        let byte = bytes[0];
        if byte == b'\\' {
            let outcome = self.osc.finish(false);
            performer.outcome(outcome, true);
            self.phase = Phase::Idle;
            self.ground = true;
            performer.escaped = false;
            return &bytes[1..];
        }
        if self.osc.candidate() {
            performer.core.active().link = None;
            performer.core.events.discard();
        }
        self.osc.clear();
        self.parser = vte::Parser::new();
        performer.escaped = true;
        self.ground = false;
        self.parser.advance(performer, &[0x1b]);
        self.phase = Phase::Escape;
        bytes
    }

    fn step<'a>(&mut self, performer: &mut Performer<'_>, mut chunk: &'a [u8]) -> &'a [u8] {
        while !chunk.is_empty() && continuation(chunk[0]) {
            self.parser.advance(performer, &chunk[..1]);
            chunk = &chunk[1..];
        }
        while !chunk.is_empty() {
            let need = span(chunk[0]);
            if need == 0 {
                self.parser.advance(performer, &chunk[..1]);
                return &chunk[1..];
            }
            if chunk.len() >= need && chunk[1..need].iter().copied().all(continuation) {
                for index in 0..need {
                    self.parser.advance(performer, &chunk[index..=index]);
                }
                return &chunk[need..];
            }
            self.parser.advance(performer, &chunk[..1]);
            chunk = &chunk[1..];
            while !chunk.is_empty() && continuation(chunk[0]) {
                self.parser.advance(performer, &chunk[..1]);
                chunk = &chunk[1..];
            }
        }
        chunk
    }
}

fn continuation(byte: u8) -> bool {
    (byte & 0xc0) == 0x80
}

fn span(byte: u8) -> usize {
    match byte {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => 0,
    }
}

fn complete(bytes: &[u8]) -> bool {
    let Some(&last) = bytes.last() else {
        return true;
    };
    if last < 0x80 {
        return true;
    }
    let limit = bytes.len().min(4);
    (1..=limit).any(|size| std::str::from_utf8(&bytes[bytes.len() - size..]).is_ok())
}
