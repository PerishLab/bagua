mod codec;
mod foreground;
mod history;
mod image;
pub mod keeper;
pub mod mount;
mod patch;
mod screen;
mod telemetry;
mod upgrade;

use crate::{Failure, Reply};
pub use codec::{Decoder, MAGIC, Pack, Unpack, encode, legacy, unpack};
pub use foreground::Foreground;
pub use history::{History, Read, Scope};
pub use image::Image;
pub use patch::{Patch, Span};
pub use screen::Screen;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub use telemetry::{Client, Echo, Engine, Histogram, Ipc, Loop, Pty, Slow, Telemetry, Transition};
pub use upgrade::{
    Continuity, Diagnostics, Lifecycle, Policy, Profile, Reaped, Restoration, Restored, SCHEMA,
    Trace, Upgrade, Witness,
};
use workspace::Id;

pub const REQUEST: usize = 131_072;
pub const FRAME: usize = 8_388_608;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub executable: String,
    #[serde(rename = "args")]
    pub arguments: Vec<String>,
    pub cwd: String,
    pub environment: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fault {
    pub code: String,
    pub message: String,
}

impl From<Failure> for Fault {
    fn from(error: Failure) -> Self {
        Self {
            code: error.code().into(),
            message: error.message().into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Message {
    Binding(mount::Binding),
    Page {
        request: u64,
        scope: mount::Scope,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        state: mount::Page,
    },
    Context {
        request: u64,
        pane: Id,
        state: Foreground,
    },
    History {
        request: u64,
        state: History,
    },
    Hello {
        version: u16,
        #[serde(default)]
        identity: Option<Image>,
        #[serde(default)]
        instance: Option<[u8; 16]>,
        #[serde(default)]
        witness: Option<Witness>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        restoration: Option<Restoration>,
        #[serde(default)]
        upgrade: Upgrade,
        #[serde(default)]
        isolated: bool,
        client: Id,
        canvas: workspace::Geometry,
    },
    Lifecycle(Lifecycle),
    Status {
        request: u64,
        state: Diagnostics,
    },
    Catalog(workspace::Snapshot),
    Reply(Reply),
    Finished {
        request: u64,
        result: Result<(), Fault>,
    },
    Process {
        pane: Id,
        io: bool,
        closing: bool,
        exited: bool,
        code: Option<i32>,
        signal: Option<i32>,
        eof: bool,
        fault: Option<Fault>,
    },
    Screen {
        pane: Id,
        state: Screen,
    },
    Patch {
        pane: Id,
        state: Patch,
    },
    Event(crate::Event),
    Reaped {
        request: u64,
        summary: Reaped,
    },
}
