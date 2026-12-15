use super::{Client, Histogram, Telemetry, Transition};
use serde::{Deserialize, Serialize};

pub const SCHEMA: u64 = 0x6261_6775_615f_000e;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Witness {
    pub schema: u64,
    pub min: u16,
    pub release: String,
}

impl Witness {
    pub fn current(release: impl Into<String>) -> Self {
        Self {
            schema: SCHEMA,
            min: crate::VERSION,
            release: release.into(),
        }
    }

    pub fn compatible(&self, other: &Self) -> bool {
        self.schema == other.schema && self.min <= crate::VERSION && other.min <= crate::VERSION
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upgrade {
    pub restart: bool,
    pub handoff: bool,
    pub manifest: bool,
}

impl Upgrade {
    pub fn native() -> Self {
        Self {
            restart: cfg!(any(target_os = "linux", target_os = "windows")),
            handoff: cfg!(any(target_os = "linux", target_os = "windows")),
            manifest: cfg!(any(target_os = "linux", target_os = "windows")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lifecycle {
    Quiescing,
    Restarting,
    Handoff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Policy {
    Retain,
    Omit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostics {
    pub instance: [u8; 16],
    pub clients: u32,
    pub sessions: u32,
    pub panes: u32,
    pub draining: bool,
    #[serde(default)]
    pub isolated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<Box<Telemetry>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<Transition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<Profile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<Trace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo: Option<Box<Client>>,
    #[serde(default, skip_serializing_if = "zero")]
    pub orphans: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub pane: u64,
    pub alternate: bool,
    pub synchronized: bool,
    pub reads: u64,
    pub rx: u64,
    pub revisions: u64,
    pub published: u64,
    pub holds: u64,
    pub timeouts: u64,
    pub write: Histogram,
    pub response: Histogram,
    pub publish: Histogram,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Trace {
    pub pane: u64,
    pub alternate: bool,
    pub synchronized: bool,
    pub write: u64,
    #[serde(rename = "first")]
    pub response: u64,
    pub visible: u64,
    pub held: u64,
    pub reads: u64,
    pub bytes: u64,
    pub frames: u64,
    pub rows: u16,
    pub screen: bool,
}

fn zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reaped {
    pub terminated: u32,
    pub removed: u32,
    pub failed: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restoration {
    pub previous: [u8; 16],
    pub panes: Vec<Restored>,
    pub sessions: Vec<Continuity>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restored {
    pub pane: workspace::Id,
    pub attached: bool,
    pub receipt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Continuity {
    pub source: workspace::Id,
    pub actor: workspace::Id,
    pub target: workspace::Id,
}
