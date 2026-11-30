use crossterm::event::KeyCode;
use protocol::wire::mount::{Location, Page, Scope};
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthChar;

struct Position {
    location: Location,
    selected: Option<String>,
    offset: usize,
}

pub(crate) struct Reader {
    pub scope: Scope,
    pub request: Option<u64>,
    pub provider: Option<String>,
    position: Position,
    stack: Vec<Position>,
    page: Option<Page>,
    index: usize,
    error: Option<String>,
    expired: bool,
    confirmed: Option<Instant>,
}

impl Position {
    fn new(location: Location) -> Self {
        Self {
            location,
            selected: None,
            offset: 0,
        }
    }
}

impl Reader {
    pub fn new(scope: Scope, provider: Option<String>) -> Self {
        Self {
            scope,
            provider,
            request: None,
            position: Position::new(Location::root()),
            stack: Vec::new(),
            page: None,
            index: 0,
            error: None,
            expired: false,
            confirmed: None,
        }
    }

    pub fn root(&self) -> bool {
        !self.expired && self.stack.is_empty()
    }

    pub fn selected(&self) -> Option<&str> {
        Some(&self.page.as_ref()?.rows.get(self.index)?.id)
    }

    pub fn menu(&mut self, binding: &protocol::wire::mount::Binding) {
        if self.expired {
            return;
        }
        let Some(source) = &binding.source else {
            return;
        };
        let rows = binding
            .domains()
            .map(|(name, state)| protocol::wire::mount::Row {
                id: name.into(),
                text: format!("{name} · {}", super::caption::status(state)),
                page: None,
            })
            .collect();
        self.page = Some(Page {
            version: 1,
            summary: String::new(),
            title: format!("Selected session {}", source.origin.session),
            rows,
            next: None,
        });
    }

    pub fn highlight(&mut self, provider: &str) {
        if let Some(index) = self
            .page
            .as_ref()
            .and_then(|p| p.rows.iter().position(|r| r.id == provider))
        {
            self.index = index;
        }
    }

    pub fn location(&self) -> Location {
        self.position.location.clone()
    }
    pub fn needs(&self) -> bool {
        self.request.is_none() && self.page.is_none() && self.error.is_none()
    }
    pub fn invalidate(&mut self) {
        self.stack.clear();
        self.expired = true;
        self.failed("Selection expired · Esc live");
    }
    pub fn failed(&mut self, reason: &str) {
        self.page = None;
        self.request = None;
        self.error = Some(reason.to_owned());
    }

    pub fn install(&mut self, page: Page, now: Instant) {
        self.confirmed = Some(now);
        self.request = None;
        self.index = 0;
        if let Some(id) = self.position.selected.take() {
            if let Some(index) = page.rows.iter().position(|row| row.id == id) {
                self.index = index;
            } else {
                self.error = Some("Item removed · select another entry".into());
            }
        }
        self.page = Some(page);
    }

    fn load(&mut self) {
        self.page = None;
        self.request = None;
        self.index = 0;
        self.error = None;
    }

    fn push(&mut self, location: Location) {
        if self.stack.len() >= 32 {
            self.error = Some("Navigation depth limit · Backspace back".into());
            return;
        }
        self.position.selected = self
            .page
            .as_ref()
            .and_then(|page| page.rows.get(self.index))
            .map(|r| r.id.clone());
        self.stack.push(std::mem::replace(
            &mut self.position,
            Position::new(location),
        ));
        self.load();
    }

    pub fn key(&mut self, key: KeyCode) -> bool {
        if matches!(key, KeyCode::Esc | KeyCode::End | KeyCode::Char('q')) {
            return false;
        }
        if self.expired {
            return true;
        }
        if matches!(key, KeyCode::Backspace | KeyCode::PageUp) {
            if let Some(previous) = self.stack.pop() {
                self.position = previous;
                self.load();
            }
            return true;
        }
        if key == KeyCode::Char('r') {
            self.position.selected = self
                .page
                .as_ref()
                .and_then(|page| page.rows.get(self.index))
                .map(|r| r.id.clone());
            self.load();
            return true;
        }
        let Some(page) = &self.page else {
            return true;
        };
        match key {
            KeyCode::Up => {
                self.index = self.index.saturating_sub(1);
                self.position.offset = 0;
            }
            KeyCode::Down => {
                self.index = (self.index + 1).min(page.rows.len().saturating_sub(1));
                self.position.offset = 0;
            }
            KeyCode::Left => self.position.offset = self.position.offset.saturating_sub(1),
            KeyCode::Right => {
                if let Some(row) = page.rows.get(self.index) {
                    self.position.offset =
                        (self.position.offset + 1).min(row.text.chars().count().saturating_sub(1));
                }
            }
            KeyCode::Enter => {
                if let Some(target) = page.rows.get(self.index).and_then(|row| row.page.clone()) {
                    self.push(Location {
                        page: target,
                        cursor: None,
                    });
                }
            }
            KeyCode::PageDown => {
                if let Some(cursor) = page.next.clone() {
                    self.push(Location {
                        page: self.position.location.page.clone(),
                        cursor: Some(cursor),
                    });
                }
            }
            _ => {}
        }
        true
    }

    fn window(&self, size: workspace::Geometry) -> (usize, usize) {
        let heading = usize::from(size.rows() > 1);
        let count = usize::from(size.rows()) - heading;
        (heading, self.index.saturating_sub(count - 1))
    }

    pub fn click(&mut self, size: workspace::Geometry, y: u16) -> bool {
        let (heading, start) = self.window(size);
        if let Some(line) = usize::from(y).checked_sub(heading) {
            let index = start + line;
            if self.page.as_ref().is_some_and(|p| index < p.rows.len()) {
                self.index = index;
                self.position.offset = 0;
                return true;
            }
        }
        false
    }

    pub fn line(&self, size: workspace::Geometry, y: u16, now: Instant) -> (String, bool) {
        let (heading, start) = self.window(size);
        let Some(page) = &self.page else {
            let label = self.error.as_deref().unwrap_or("Reading selected session…");
            return (if y == 0 { label.into() } else { String::new() }, false);
        };
        if y == 0 && heading != 0 {
            let stale = self
                .confirmed
                .is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_secs(30));
            let age = if stale { "Stale · r refresh · " } else { "" };
            let more = if page.next.is_some() {
                " · PgDn more"
            } else {
                ""
            };
            return (
                self.error.clone().unwrap_or_else(|| {
                    format!(
                        "{age}{}{} · Enter open · Backspace back · Esc live",
                        page.title, more
                    )
                }),
                true,
            );
        }
        let index = start + usize::from(y) - heading;
        let Some(row) = page.rows.get(index) else {
            return (
                if page.rows.is_empty() && index == 0 {
                    "(empty)".into()
                } else {
                    String::new()
                },
                false,
            );
        };
        let selected = index == self.index;
        let mut result = String::new();
        let mut width = 0;
        for ch in row
            .text
            .chars()
            .skip(if selected { self.position.offset } else { 0 })
        {
            let ch = if ch.is_control() { ' ' } else { ch };
            width += UnicodeWidthChar::width(ch).unwrap_or(0);
            if width > usize::from(size.columns()) {
                result.pop();
                result.push('…');
                break;
            }
            result.push(ch);
        }
        (result, selected)
    }
}
