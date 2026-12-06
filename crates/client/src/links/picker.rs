use workspace::Id;

pub(crate) struct Picker {
    pub pane: Id,
    items: Vec<String>,
    index: usize,
}

impl Picker {
    pub fn new(pane: Id, items: Vec<String>) -> Self {
        Self {
            pane,
            items,
            index: 0,
        }
    }

    pub fn selected(&self) -> &str {
        &self.items[self.index]
    }

    pub fn select(&mut self, index: usize) -> bool {
        if index >= self.items.len() {
            return false;
        }
        self.index = index;
        true
    }

    pub fn step(&mut self, step: isize) {
        self.index = self
            .index
            .saturating_add_signed(step)
            .min(self.items.len() - 1);
    }

    pub fn line(&self, rows: u16, row: u16) -> (String, bool) {
        if row == 0 && rows > 1 {
            return ("Links  Enter copy  o open  Esc close".into(), false);
        }
        let slots = usize::from(rows.saturating_sub(1).max(1));
        let top = self.index.saturating_sub(slots - 1);
        let index = top + usize::from(row.saturating_sub(1));
        let Some(uri) = self.items.get(index) else {
            return (String::new(), false);
        };
        let label = if index < 9 {
            format!("{} ", index + 1)
        } else {
            String::new()
        };
        (format!("{label}{uri}"), index == self.index)
    }
}
