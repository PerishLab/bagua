use super::App;
use std::time::Duration;

impl App {
    pub fn isolated(&mut self, value: bool) {
        if self.isolated != value {
            self.isolated = value;
            self.dirty = true;
        }
    }

    pub fn status(&mut self, value: impl Into<String>) {
        self.notice = value
            .into()
            .chars()
            .map(|c| if c.is_control() { '?' } else { c })
            .take(512)
            .collect();
        self.expires = self.now.checked_add(Duration::from_secs(2));
        self.dirty = true;
        self.urgent = false;
    }
    pub fn error(&mut self, value: impl Into<String>) {
        self.status(value);
        self.urgent = true;
    }

    pub fn recovering(&mut self, value: bool) {
        if value {
            self.unlink();
        }
        if self.recovering != value {
            self.recovering = value;
            self.dirty = true;
        }
    }

    pub fn qualified(&mut self, value: bool) {
        if self.qualified != value {
            self.qualified = value;
            self.dirty = true;
        }
    }

    pub fn reconnecting(&mut self, value: bool) {
        if value {
            self.unlink();
        }
        if self.reconnecting != value {
            self.reconnecting = value;
            self.dirty = true;
        }
    }

    pub fn reset(&mut self, actor: workspace::Id, session: workspace::Id) {
        self.unlink();
        self.instance(None);
        self.actor = actor;
        self.session = session;
        self.catalog = None;
        self.screens.clear();
        self.faults.clear();
        self.past = super::history::Past::default();
        self.records.clear();
        self.selection = None;
        self.pointer = None;
        self.reconnecting = false;
        self.recovering = false;
        self.done = false;
        self.drift = false;
        self.isolated = false;
        self.qualified = false;
        self.dirty = true;
    }

    pub fn pending(&self) -> Option<workspace::Id> {
        let pane = self.focus()?;
        let active = self
            .session()?
            .windows()
            .flat_map(|w| w.panes())
            .find(|p| p.id() == pane)?;
        (active.state() == workspace::State::Pending).then_some(pane)
    }

    pub fn name(&self) -> Option<String> {
        self.session().map(|s| s.name().to_owned())
    }

    pub(crate) fn mode(&self) -> String {
        if self.reconnecting {
            return "Reconnecting".into();
        }
        if self.recovering {
            return "Recovering".into();
        }
        if self.reading().is_some() {
            return if self.controller() {
                "Mount"
            } else {
                "Observe Mount"
            }
            .into();
        }
        let selecting = self.selection.is_some();
        let browsing = self.past.view.is_some();
        let role = match (self.controller(), selecting, browsing) {
            (false, true, _) => "Observe Copy",
            (false, false, true) => "Observe History",
            (false, false, false) => "Observe",
            (true, true, _) => "Copy",
            (true, false, true) => "History",
            (true, false, false) => "Live",
        };
        if let Some(selection) = &self.selection {
            return format!("{role} {},{}", selection.end.x + 1, selection.end.y + 1);
        }
        if let Some(view) = &self.past.view {
            return format!("{role} {}", super::history::offset(view));
        }
        role.into()
    }

    pub(crate) fn badge(&self, pane: workspace::Id) -> Option<String> {
        if let Some(selection) = self.selection.as_ref().filter(|s| s.pane == pane) {
            return Some(format!(
                "Copy {},{}",
                selection.end.x + 1,
                selection.end.y + 1
            ));
        }
        self.offset(pane).map(|text| format!("History {text}"))
    }

    pub(crate) fn local(&self) -> bool {
        self.selection.is_some() || self.past.view.is_some()
    }
}
