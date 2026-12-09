use crate::{Extent, Point, Revision};

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub revision: Revision,
    pub unsupported: u64,
    pub bells: u64,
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
    unsupported: u64,
    bells: u64,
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

    pub fn reset(&mut self) {
        self.keyboard = Default::default();
        self.synchronized = false;
        self.held = 0;
    }

    pub fn synchronize(&mut self, active: bool) {
        self.synchronized = active;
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
