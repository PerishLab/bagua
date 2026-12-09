use super::{App, validate};
use protocol::{
    Command, Failure,
    wire::{History, Read},
};
use terminal::Key;
use workspace::Id;

#[derive(Default)]
pub(super) struct Past {
    pub view: Option<History>,
    wanted: Option<(Id, Read)>,
    request: Option<u64>,
    delta: Option<(Id, i32)>,
    ticket: u64,
}

impl Past {
    pub(super) fn active(&self) -> bool {
        self.view.is_some() || self.wanted.is_some() || self.delta.is_some()
    }

    pub(super) fn target(&self) -> Option<Id> {
        let wanted = self.wanted.as_ref().map(|(pane, _)| *pane);
        self.view
            .as_ref()
            .map(|view| view.scope.pane)
            .or(wanted)
            .or(self.delta.map(|(pane, _)| pane))
    }
}

impl App {
    pub(super) fn browsing(&mut self, input: protocol::Input) -> Result<Vec<Command>, Failure> {
        match input {
            protocol::Input::Key(Key::Escape | Key::End) => {
                self.live();
                Ok(Vec::new())
            }
            protocol::Input::Key(Key::Previous) => self.handle(crate::Gesture::History(-1)),
            protocol::Input::Key(Key::Next) => self.handle(crate::Gesture::History(1)),
            _ => Err(Failure::Unavailable),
        }
    }

    pub fn history(&self, pane: Id) -> Option<&History> {
        self.past
            .view
            .as_ref()
            .filter(|view| view.scope.pane == pane)
    }

    pub(crate) fn offset(&self, pane: Id) -> Option<String> {
        self.history(pane).map(offset)
    }

    pub fn current(&self, pane: Id, read: &Read) -> bool {
        self.past
            .wanted
            .as_ref()
            .is_some_and(|wanted| wanted == &(pane, read.clone()))
    }

    pub fn bind(&mut self, request: u64, pane: Id, read: &Read) {
        if self.current(pane, read) {
            self.past.request = Some(request);
        }
    }

    pub fn discard(&mut self, pane: Id, read: &Read) {
        if self.past.request.is_none() && self.current(pane, read) {
            self.past.wanted = None;
            self.past.delta = None;
        }
    }

    pub fn scrolling(&mut self) -> Option<Command> {
        if self.past.request.is_some() || self.past.wanted.is_some() {
            return None;
        }
        let (pane, rows) = self.past.delta.take()?;
        let blocked = self
            .screen(pane)
            .is_none_or(|screen| screen.modes.alternate);
        if rows == 0 || self.focus() != Some(pane) || blocked {
            return None;
        }
        self.scroll(pane, rows).ok()?.into_iter().next()
    }

    pub(crate) fn live(&mut self) {
        self.unlink();
        self.cancel();
        self.past.view = None;
        self.past.wanted = None;
        self.past.delta = None;
        self.selection = None;
        self.dirty = true;
    }

    pub(crate) fn scroll(&mut self, pane: Id, rows: i32) -> Result<Vec<Command>, Failure> {
        if rows == 0 {
            return Ok(Vec::new());
        }
        if self.past.request.is_some() {
            let total = match self.past.delta {
                Some((target, prior)) if target == pane => prior.saturating_add(rows),
                _ => rows,
            }
            .clamp(-(terminal::HISTORY as i32), terminal::HISTORY as i32);
            self.past.delta = (total != 0).then_some((pane, total));
            return Ok(Vec::new());
        }
        let rows = match self.past.delta.take() {
            Some((target, prior)) if target == pane => prior.saturating_add(rows),
            _ => rows,
        };
        if rows == 0 {
            return Ok(Vec::new());
        }
        let mut read = Read::default();
        if let Some(view) = self.history(pane) {
            let (base, column) = match &self.past.wanted {
                Some((target, prior)) if *target == pane && prior.scope == Some(view.scope) => {
                    (prior.top.unwrap_or(view.top), prior.column)
                }
                _ => (view.top, view.column),
            };
            let top = base.saturating_add_signed(i64::from(rows)).max(view.start);
            if top >= view.next {
                self.live();
                return Ok(Vec::new());
            }
            read.scope = Some(view.scope);
            read.top = Some(top);
            read.column = column;
        } else {
            let prior = match &self.past.wanted {
                Some((target, prior)) if *target == pane && prior.scope.is_none() => {
                    -i32::from(prior.back)
                }
                _ => 0,
            };
            let total = prior.saturating_add(rows);
            if total >= 0 {
                if prior < 0 {
                    self.past.wanted = None;
                }
                return Ok(Vec::new());
            }
            let limit = i32::from(terminal::ROWS);
            let clamped = total.max(-limit);
            let excess = total - clamped;
            self.past.delta = (excess != 0).then_some((pane, excess));
            read.back = clamped.unsigned_abs() as u16;
        }
        self.read(pane, read)
    }

    fn read(&mut self, pane: Id, mut read: Read) -> Result<Vec<Command>, Failure> {
        self.past.ticket = self.past.ticket.checked_add(1).ok_or(Failure::Identity)?;
        read.ticket = self.past.ticket;
        self.past.wanted = Some((pane, read.clone()));
        self.past.request = None;
        self.selection = None;
        Ok(vec![Command::History { pane, read }])
    }

    pub(super) fn horizontal(&mut self, key: Key) -> Result<Vec<Command>, Failure> {
        let pane = self.focus().ok_or(Failure::Target)?;
        let view = self.history(pane).ok_or(Failure::Target)?;
        if self.past.request.is_some() {
            return Ok(Vec::new());
        }
        let (top, base) = match &self.past.wanted {
            Some((target, prior)) if *target == pane && prior.scope == Some(view.scope) => {
                (prior.top.unwrap_or(view.top), prior.column)
            }
            _ => (view.top, view.column),
        };
        let column = match key {
            Key::Left => base.saturating_sub(4),
            Key::Right => base
                .saturating_add(4)
                .min(terminal::COLUMNS - view.screen.extent.width()),
            _ => return Ok(Vec::new()),
        };
        self.read(
            pane,
            Read {
                scope: Some(view.scope),
                top: Some(top),
                column,
                ticket: 0,
                back: 0,
            },
        )
    }

    pub(super) fn past(&mut self, request: u64, view: History) -> Result<(), Failure> {
        if self.past.request != Some(request) {
            return Ok(());
        }
        let pane = view.scope.pane;
        let matching = self
            .past
            .wanted
            .as_ref()
            .is_some_and(|(wanted, read)| *wanted == pane && read.ticket == view.ticket);
        if !matching {
            self.past.request = None;
            return Ok(());
        }
        validate::screen(&view.screen)?;
        let (_, read) = self.past.wanted.as_ref().unwrap();
        if view.start > view.top
            || view.top >= view.next
            || view.next - view.start > terminal::HISTORY as u64
        {
            return Err(Failure::Baseline);
        }
        if read.scope.is_some_and(|scope| scope != view.scope)
            || read.top.is_some_and(|top| top != view.top)
            || read.column != view.column
        {
            return Err(Failure::Baseline);
        }
        if view.screen.cursor.visible
            || view.screen.modes.alternate
            || view.bytes > terminal::STORAGE
        {
            return Err(Failure::Payload);
        }
        if self
            .admitted(pane)
            .is_none_or(|live| self.focus() != Some(pane) || live.extent != view.screen.extent)
        {
            self.past.wanted = None;
            self.past.request = None;
            self.past.delta = None;
            return Ok(());
        }
        self.past.view = Some(view);
        self.past.wanted = None;
        self.past.request = None;
        self.dirty = true;
        Ok(())
    }

    pub(super) fn finished(&mut self, request: u64) {
        if self.past.request == Some(request) {
            self.past.wanted = None;
            self.past.request = None;
        }
    }

    pub(super) fn refusal(&mut self, request: u64, code: &str, fallback: &str) {
        if self.past.request == Some(request) && self.past.wanted.is_none() {
            self.past.request = None;
            return;
        }
        if self.past.request != Some(request) || code != Failure::Baseline.code() {
            if self.past.request == Some(request) {
                self.past.delta = None;
            }
            self.finished(request);
            self.error(fallback);
            return;
        }
        let scoped = self
            .past
            .wanted
            .as_ref()
            .is_some_and(|(_, read)| read.scope.is_some());
        self.past.delta = None;
        self.finished(request);
        if scoped {
            self.live();
            self.error("History expired. Scroll up to reopen");
        } else {
            self.error("No scrollback retained in this pane");
        }
    }
}

pub(super) fn offset(view: &History) -> String {
    let back = view.next.saturating_sub(view.top);
    let retained = view.next.saturating_sub(view.start);
    if view.column > 0 {
        format!("{back}/{retained} +{}", view.column)
    } else {
        format!("{back}/{retained}")
    }
}
