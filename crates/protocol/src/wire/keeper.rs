use super::{Fault, Foreground, Program};
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const LIMIT: usize = 2_097_152;
pub const OUTPUT: u8 = 0x01;
pub const INPUT: u8 = 0x01;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub replay: bool,
    pub context: bool,
    #[serde(default)]
    pub binary: bool,
}

impl Capability {
    pub const fn current() -> Self {
        Self {
            replay: true,
            context: true,
            binary: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    pub program: Program,
    pub columns: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Input(Vec<u8>),
    Resize { columns: u16, rows: u16 },
    Context,
    Terminate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    Hello {
        version: u32,
        capabilities: Capability,
        pane: u64,
        instance: [u8; 16],
        pid: u32,
        exited: Option<Exit>,
    },
    Output(Vec<u8>),
    Eof,
    Exit(Exit),
    Context(Result<Foreground, Fault>),
    Fault(Fault),
}
