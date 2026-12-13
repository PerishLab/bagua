use protocol::wire::Telemetry;
use std::time::{Duration, Instant};

pub(super) const WINDOW: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Metrics {
    sink: Option<Box<dyn FnMut(Telemetry) + Send>>,
    deadline: Option<Instant>,
    activity: [u64; 3],
    previous: Telemetry,
}

impl Metrics {
    pub fn observe(&mut self, sink: impl FnMut(Telemetry) + Send + 'static) {
        self.sink = Some(Box::new(sink));
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn sample(&mut self, state: &mut Telemetry, now: Instant, running: bool) {
        let Some(sink) = &mut self.sink else {
            return;
        };
        let activity = [state.pty.rx, state.pty.tx, state.terminal.published];
        if activity != self.activity {
            self.activity = activity;
            self.deadline.get_or_insert(now + WINDOW);
        }
        match self.deadline {
            None => {
                state.interval(&mut self.previous);
            }
            Some(at) if !running || now >= at => {
                self.deadline = None;
                sink(state.interval(&mut self.previous));
            }
            Some(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn windows() {
        let mut metrics = Metrics::default();
        let (send, receive) = mpsc::channel();
        metrics.observe(move |state| send.send(state).unwrap());
        let now = Instant::now();
        let mut state = Telemetry::default();
        state.pty.rx = 1;
        state.host.rpc.record(500_000);
        metrics.sample(&mut state, now, true);
        assert_eq!(metrics.deadline(), Some(now + WINDOW));
        metrics.sample(&mut state, now + WINDOW, true);
        assert_eq!(receive.try_recv().unwrap().host.rpc.peak, 500_000);

        state.host.rpc.record(700_000);
        metrics.sample(&mut state, now + WINDOW, true);
        assert_eq!(metrics.deadline(), None);
        assert!(receive.try_recv().is_err());

        state.pty.rx = 2;
        state.host.rpc.record(40_000);
        metrics.sample(&mut state, now + WINDOW, true);
        state.host.rpc.record(40_000);
        metrics.sample(&mut state, now + WINDOW, false);
        let window = receive.try_recv().unwrap();
        assert_eq!(window.host.rpc.samples, 2);
        assert_eq!(window.host.rpc.total, 80_000);
        assert_eq!(window.host.rpc.peak, 40_000);
        assert_eq!(window.host.rpc.quantile(990), 40_000);
        assert_eq!(state.host.rpc.samples, 4);
        assert_eq!(state.host.rpc.peak, 700_000);
        assert_eq!(state.host.rpc.total, 1_280_000);
        metrics.sample(&mut state, now + WINDOW, false);
        assert!(receive.try_recv().is_err());
    }
}
