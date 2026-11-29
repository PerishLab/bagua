use serde::{Deserialize, Serialize};
use workspace::Id;

pub const BYTES: usize = 65_536;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub runtime: String,
    pub namespace: String,
    pub session: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub provider: String,
    pub origin: Origin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Location {
    pub page: String,
    pub cursor: Option<String>,
}

impl Location {
    pub fn root() -> Self {
        Self {
            page: "root".into(),
            cursor: None,
        }
    }

    pub fn valid(&self) -> bool {
        reference(&self.page) && self.cursor.as_deref().is_none_or(reference)
    }
}

fn reference(value: &str) -> bool {
    !value.is_empty() && value.len() <= BYTES && !value.chars().any(char::is_control)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    pub instance: [u8; 16],
    pub pane: Id,
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Show,
    Select(Option<Source>),
    Read(Location),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub scope: Scope,
    pub source: Option<Source>,
    pub summary: String,
    pub confirmed: Option<u64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub id: String,
    pub text: String,
    pub page: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub version: u16,
    pub summary: String,
    pub title: String,
    pub rows: Vec<Row>,
    pub next: Option<String>,
}

impl Page {
    pub fn valid(&self) -> bool {
        let mut ids = std::collections::BTreeSet::new();
        if self.version != 1 || self.rows.len() > 32 {
            return false;
        }
        self.next.as_deref().is_none_or(reference)
            && self.rows.iter().all(|row| {
                reference(&row.id)
                    && ids.insert(&row.id)
                    && row.page.as_deref().is_none_or(reference)
            })
    }
}
