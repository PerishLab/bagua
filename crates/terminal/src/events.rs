use crate::{Extent, Point, Revision};

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub revision: Revision,
    pub unsupported: u64,
    pub bells: u64,
    pub scrolled: u64,
    pub clears: u64,
    pub primary: u64,
    pub synchronized: bool,
    pub replies: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(crate) struct Posture {
    pub extent: Extent,
    pub cursor: Point,
    pub alternate: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Sequence<'a> {
    pub prefix: (Option<u8>, Option<u8>),
    pub groups: &'a [&'a [u16]],
    pub action: char,
}

#[derive(Default)]
pub(crate) struct Events {
    pub history: crate::History,
    pub keyboard: crate::keyboard::Keyboard,
    pub synchronized: bool,
    pub held: usize,
    synced: bool,
    unsupported: u64,
    bells: u64,
    scrolled: u64,
    clears: u64,
    primary: u64,
    replies: Vec<u8>,
}

impl Events {
    pub fn new(history: crate::History) -> Self {
        Self {
            history,
            ..Self::default()
        }
    }

    pub fn bell(&mut self) {
        self.bells += 1;
    }

    pub fn discard(&mut self) {
        self.unsupported += 1;
    }

    pub fn penalize(&mut self, amount: u64) {
        self.unsupported = self.unsupported.saturating_add(amount);
    }

    pub fn scroll(&mut self, lines: u64) {
        self.scrolled = self.scrolled.saturating_add(lines);
    }

    pub fn clear(&mut self, primary: bool) {
        self.clears = self.clears.saturating_add(1);
        self.primary = self.primary.saturating_add(u64::from(primary));
    }

    pub fn reset(&mut self) {
        self.keyboard = Default::default();
        self.synced |= self.synchronized;
        self.synchronized = false;
        self.held = 0;
    }

    pub fn synchronize(&mut self, active: bool) {
        self.synchronized = active;
        self.synced = true;
        self.held = 0;
    }

    pub fn respond(&mut self, posture: Posture, sequence: Sequence<'_>) {
        if sequence.action == 'u'
            && sequence.prefix.1.is_none()
            && let Some((reply, partial)) = sequence.prefix.0.and_then(|prefix| {
                self.keyboard
                    .apply(posture.alternate, prefix, sequence.groups)
            })
        {
            self.replies.extend(reply);
            if partial {
                self.discard();
            }
            return;
        }
        match query(posture, sequence) {
            Some(reply) => self.replies.extend_from_slice(reply.as_bytes()),
            None => self.discard(),
        }
    }

    pub fn take(&mut self, revision: Revision) -> Report {
        Report {
            revision,
            unsupported: std::mem::take(&mut self.unsupported),
            bells: std::mem::take(&mut self.bells),
            scrolled: std::mem::take(&mut self.scrolled),
            clears: std::mem::take(&mut self.clears),
            primary: std::mem::take(&mut self.primary),
            synchronized: self.synchronized || std::mem::take(&mut self.synced),
            replies: std::mem::take(&mut self.replies),
        }
    }
}

fn query(posture: Posture, sequence: Sequence<'_>) -> Option<String> {
    if sequence.prefix != (None, None) || sequence.groups.len() != 1 {
        return None;
    }
    if sequence.groups[0].len() != 1 {
        return None;
    }
    match (sequence.action, sequence.groups[0][0]) {
        ('c', 0) => Some("\x1b[?1;2c".into()),
        ('n', 5) => Some("\x1b[0n".into()),
        ('n', 6) => {
            let columns = posture.extent.width();
            Some(format!(
                "\x1b[{};{}R",
                posture.cursor.y + 1,
                posture.cursor.x.min(columns - 1) + 1
            ))
        }
        ('t', 18) => Some(format!(
            "\x1b[8;{};{}t",
            posture.extent.height(),
            posture.extent.width()
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::{Engine, Extent, Point};

    #[test]
    fn signals() {
        let mut engine = Engine::new(Extent::new(10, 3).unwrap(), 16).unwrap();
        let report = engine.feed(b"a\r\nb\r\nc\r\nd\r\ne").unwrap();
        assert_eq!(report.scrolled, 2);
        assert_eq!(report.clears, 0);
        assert_eq!(engine.position(), Point { x: 1, y: 2 });

        let cleared = engine.feed(b"\x1b[2J\x1b[3J").unwrap();
        assert_eq!(cleared.scrolled, 0);
        assert_eq!(cleared.clears, 2);
        assert_eq!(cleared.primary, 2);

        let alternate = engine
            .feed(b"\x1b[?1049h1\r\n2\r\n3\r\n4\x1b[2J\x1b[3J")
            .unwrap();
        assert_eq!(alternate.scrolled, 0);
        assert_eq!(alternate.clears, 1);
        assert_eq!(alternate.primary, 0);

        let region = engine
            .feed(b"\x1b[?1049l\x1b[2;3r\x1b[3;1Hx\r\ny\r\nz")
            .unwrap();
        assert_eq!(region.scrolled, 0);
        assert!(!region.synchronized);

        let brief = engine.feed(b"\x1b[?1049h\x1b[2J\x1b[?1049l").unwrap();
        assert_eq!(brief.clears, 1);
        assert_eq!(brief.primary, 0);
        assert!(!engine.modes().alternate);

        let reset = engine.feed(b"\x1bc").unwrap();
        assert_eq!(reset.clears, 1);
        assert_eq!(reset.primary, 1);
        assert!(!reset.synchronized);

        let unsynced = engine.feed(b"\x1b[2J\x1b[3J").unwrap();
        assert_eq!(unsynced.clears, 2);
        assert!(!unsynced.synchronized);

        let framed = engine.feed(b"\x1b[?2026h\x1b[2Jhi\x1b[?2026l").unwrap();
        assert_eq!(framed.clears, 1);
        assert!(framed.synchronized);
        assert!(!engine.synchronized());

        let after = engine.feed(b"\x1b[2J").unwrap();
        assert_eq!(after.clears, 1);
        assert!(!after.synchronized);

        let open = engine.feed(b"\x1b[?2026hpart").unwrap();
        assert!(open.synchronized);
        assert!(engine.synchronized());
        let middle = engine.feed(b"more").unwrap();
        assert!(middle.synchronized);
        let close = engine.feed(b"end\x1b[?2026l").unwrap();
        assert!(close.synchronized);
        assert!(!engine.synchronized());
        let idle = engine.feed(b"plain").unwrap();
        assert!(!idle.synchronized);
    }
}
