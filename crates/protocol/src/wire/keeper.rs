use super::{Fault, Foreground, Program};
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const LIMIT: usize = 2_097_152;
pub const OUTPUT: u8 = 0x01;
pub const INPUT: u8 = 0x01;
pub const WRITE: u8 = 0x05;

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
    Write(Vec<u8>),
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
        #[serde(default)]
        receipt: bool,
    },
    Output(Vec<u8>),
    Written(u32),
    Eof,
    Exit(Exit),
    Context(Result<Foreground, Fault>),
    Fault(Fault),
}

#[cfg(test)]
mod tests {
    use super::{Capability, Event, VERSION};

    #[test]
    fn hello() {
        let hello = Event::Hello {
            version: VERSION,
            capabilities: Capability::current(),
            pane: 1,
            instance: [2; 16],
            pid: 3,
            exited: None,
            receipt: true,
        };
        let mut value = serde_json::to_value(&hello).unwrap();
        assert_eq!(
            serde_json::from_value::<Event>(value.clone()).unwrap(),
            hello
        );
        value["Hello"].as_object_mut().unwrap().remove("receipt");
        assert!(matches!(
            serde_json::from_value::<Event>(value.clone()).unwrap(),
            Event::Hello { receipt: false, .. }
        ));
        value["Hello"]["capabilities"]["receipt"] = true.into();
        assert!(serde_json::from_value::<Event>(value).is_err());
    }
}
