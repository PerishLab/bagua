use crate::Revision;

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub revision: Revision,
    pub unsupported: u64,
    pub bells: u64,
    pub replies: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct Events {
    pub history: crate::History,
    pub columns: u16,
    pub keyboard: crate::keyboard::Keyboard,
    pub synchronized: bool,
    pub held: usize,
    unsupported: u64,
    bells: u64,
    replies: Vec<u8>,
}

impl Events {
    pub fn new(history: crate::History, columns: u16) -> Self {
        Self {
            history,
            columns,
            ..Self::default()
        }
    }

    pub fn bell(&mut self) {
        self.bells += 1;
    }

    pub fn discard(&mut self) {
        self.unsupported += 1;
    }

    pub fn adjust(&mut self, delta: i8) {
        if delta < 0 {
            self.unsupported = self.unsupported.saturating_sub(delta.unsigned_abs().into());
        } else {
            self.unsupported = self.unsupported.saturating_add(delta.unsigned_abs().into());
        }
    }

    pub fn respond(
        &mut self,
        screen: &vt100::Screen,
        prefix: (Option<u8>, Option<u8>),
        params: &[&[u16]],
        action: char,
    ) {
        if let Some(value) = synchronized(prefix, params, action) {
            self.synchronized = value;
            self.held = 0;
            return;
        }
        if action == 'u'
            && prefix.1.is_none()
            && let Some((reply, partial)) = prefix.0.and_then(|prefix| {
                self.keyboard
                    .apply(screen.alternate_screen(), prefix, params)
            })
        {
            self.replies.extend(reply);
            if partial {
                self.discard();
            }
            return;
        }
        match query(screen, prefix, params, action) {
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

fn synchronized(prefix: (Option<u8>, Option<u8>), params: &[&[u16]], action: char) -> Option<bool> {
    if prefix != (Some(b'?'), None) || params != [&[2026][..]] {
        return None;
    }
    match action {
        'h' => Some(true),
        'l' => Some(false),
        _ => None,
    }
}

fn query(
    screen: &vt100::Screen,
    prefix: (Option<u8>, Option<u8>),
    params: &[&[u16]],
    action: char,
) -> Option<String> {
    if prefix != (None, None) || params.len() != 1 || params[0].len() != 1 {
        return None;
    }
    match (action, params[0][0]) {
        ('c', 0) => Some("\x1b[?1;2c".into()),
        ('n', 5) => Some("\x1b[0n".into()),
        ('n', 6) => {
            let (row, col) = screen.cursor_position();
            let (_, columns) = screen.size();
            Some(format!(
                "\x1b[{};{}R",
                row + 1,
                col.min(columns.get() - 1) + 1
            ))
        }
        ('t', 18) => {
            let (rows, columns) = screen.size();
            Some(format!("\x1b[8;{};{}t", rows, columns))
        }
        _ => None,
    }
}
