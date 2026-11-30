use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    Offer,
    Follow {
        actor: Id,
        domain: Domain,
    },
    Sample(Sample),
    Select(Option<Source>),
    Read(Location),
    Bind {
        source: Source,
        additional: Vec<String>,
    },
    Query {
        provider: String,
        location: Location,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Front {
    Waiting,
    Confirmed(u64),
    Lost,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Domain {
    pub provider: String,
    pub namespace: String,
    pub additional: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    pub stamp: u64,
    pub thread: Option<String>,
}

impl Sample {
    pub fn valid(value: &str) -> bool {
        value.len() == 36
            && value.bytes().enumerate().all(|(index, byte)| {
                if [8, 13, 18, 23].contains(&index) {
                    byte == b'-'
                } else {
                    byte.is_ascii_hexdigit()
                }
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<Front>,
    pub scope: Scope,
    pub source: Option<Source>,
    #[serde(flatten)]
    pub state: Summary,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub additional: BTreeMap<String, Summary>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub summary: String,
    pub confirmed: Option<u64>,
    pub error: Option<String>,
}

impl Binding {
    pub fn empty(scope: Scope) -> Self {
        Self {
            scope,
            front: None,
            source: None,
            state: Summary::default(),
            additional: BTreeMap::new(),
        }
    }

    pub fn domains(&self) -> impl Iterator<Item = (&str, &Summary)> {
        self.source
            .iter()
            .map(|s| (s.provider.as_str(), &self.state))
            .chain(
                self.additional
                    .iter()
                    .map(|(name, state)| (name.as_str(), state)),
            )
    }

    pub fn state(&mut self, name: &str) -> Option<&mut Summary> {
        if self.source.as_ref().is_some_and(|s| s.provider == name) {
            Some(&mut self.state)
        } else {
            self.additional.get_mut(name)
        }
    }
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
