use super::Host;
use protocol::wire::Telemetry;
use std::time::Duration;

pub(super) fn micros(elapsed: Duration) -> u64 {
    elapsed.as_micros().try_into().unwrap_or(u64::MAX)
}

impl Host {
    pub fn telemetry(&self) -> Telemetry {
        self.telemetry
    }

    pub(crate) fn waited(&mut self, handles: usize, idle: bool) {
        let state = &mut self.telemetry.host;
        state.handles = state.handles.max(handles as u64);
        state.idle = state.idle.saturating_add(u64::from(idle));
    }
}
