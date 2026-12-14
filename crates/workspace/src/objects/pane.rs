use crate::{Failure, Id, Lease};

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Pending,
    Failed,
    Running,
    Exited(Option<i32>),
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Pane {
    id: Id,
    state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lease: Option<Lease>,
}

impl Pane {
    pub(crate) fn new(id: Id) -> Self {
        Self {
            id,
            state: State::Pending,
            lease: None,
        }
    }

    pub fn id(&self) -> Id {
        self.id
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn lease(&self) -> Option<Lease> {
        self.lease
    }

    pub(crate) fn bind(&mut self, lease: Option<Lease>) {
        self.lease = lease;
    }

    pub(crate) fn observe(&mut self, state: State) -> Result<(), Failure> {
        match (self.state, state) {
            (State::Pending, State::Running | State::Failed)
            | (State::Running, State::Exited(_)) => self.state = state,
            _ => return Err(Failure::State),
        }
        Ok(())
    }
}
