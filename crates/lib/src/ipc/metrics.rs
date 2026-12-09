use protocol::wire::Telemetry;
use std::time::{Duration, Instant};

pub(super) const WINDOW: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Metrics {
    sink: Option<Box<dyn FnMut(Telemetry) + Send>>,
    deadline: Option<Instant>,
    activity: [u64; 3],
}

impl Metrics {
    pub fn observe(&mut self, sink: impl FnMut(Telemetry) + Send + 'static) {
        self.sink = Some(Box::new(sink));
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn sample(&mut self, state: impl FnOnce() -> Telemetry) {
        if self.sink.is_none() {
            return;
        }
        let state = state();
        let now = Instant::now();
        let activity = [state.pty.rx, state.pty.tx, state.terminal.published];
        if activity != self.activity {
            self.activity = activity;
            self.deadline.get_or_insert(now + WINDOW);
        }
        if self.deadline.is_some_and(|at| now >= at) {
            self.finish(state);
        }
    }

    pub fn finish(&mut self, state: Telemetry) {
        if self.deadline.take().is_some()
            && let Some(sink) = &mut self.sink
        {
            sink(state);
        }
    }
}
