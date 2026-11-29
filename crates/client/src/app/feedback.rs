use super::App;
use std::time::Duration;

impl App {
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
        if self.recovering != value {
            self.recovering = value;
            self.dirty = true;
        }
    }

    pub(crate) fn mode(&self) -> String {
        if self.recovering {
            return "Recovering".into();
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
        if let Some(view) = &self.past.view {
            return format!("{role} {} / {}", view.top, view.next);
        }
        if let Some(selection) = &self.selection {
            return format!("{role} {},{}", selection.end.x + 1, selection.end.y + 1);
        }
        role.into()
    }
}
