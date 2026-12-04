use std::time::Duration;

pub const GRACE: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Foreground {
    pub pid: u32,
    pub session: u32,
    pub started: u64,
    pub command: String,
    pub cwd: std::path::PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

impl Exit {
    pub fn success(self) -> bool {
        self.code == Some(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub exit: Option<Exit>,
    pub io: bool,
    pub closing: bool,
}

impl Status {
    pub fn closed(self) -> bool {
        !self.io && self.exit.is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Absent,
    Running,
    Exited(Option<i32>),
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Started,
    Exited(Option<i32>),
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transition;

#[derive(Debug, Default)]
pub struct Lifecycle {
    state: State,
}

impl Lifecycle {
    pub fn state(&self) -> State {
        self.state
    }

    pub fn observe(&mut self, event: Event) -> Result<State, Transition> {
        let next = match (self.state, event) {
            (State::Absent, Event::Started) => State::Running,
            (State::Running, Event::Exited(code)) => State::Exited(code),
            (State::Exited(_), Event::Closed) => State::Closed,
            _ => return Err(Transition),
        };
        self.state = next;
        Ok(next)
    }
}
