use super::*;
use protocol::Input;
use terminal::{Action, Direction, Modifiers};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key(Id, Direction, Modifiers);

impl Key {
    fn from(command: &Command, app: &App) -> Option<Self> {
        let Command::Send {
            pane,
            input: Input::Mouse(mouse),
        } = command
        else {
            return None;
        };
        let Action::Wheel(direction) = mouse.action else {
            return None;
        };
        app.screen(*pane)?
            .modes
            .alternate
            .then_some(Self(*pane, direction, mouse.modifiers))
    }
}

pub(in crate::tui::runner) struct Burst {
    key: Key,
    queued: bool,
    until: Option<Instant>,
}

impl Burst {
    fn new(key: Key) -> Self {
        Self {
            key,
            queued: false,
            until: None,
        }
    }

    fn route(slot: &mut Option<Self>, key: Key) -> bool {
        let burst = slot.get_or_insert_with(|| Self::new(key));
        if burst.key != key {
            *burst = Self::new(key);
        }
        std::mem::replace(&mut burst.queued, true)
    }

    pub(in crate::tui::runner) fn sent(&mut self, now: Instant) {
        self.queued = false;
        self.until = Some(now + flow::refresh::FRAME);
    }

    pub(in crate::tui::runner) fn waiting(&mut self, now: Instant) -> bool {
        if self.until.is_some_and(|at| at > now) {
            return true;
        }
        self.until = None;
        false
    }
}

impl Runner {
    pub(in crate::tui::runner) fn admit(&mut self, command: Command) -> bool {
        if let Some(key) = Key::from(&command, &self.app) {
            return self.scroll(key, command);
        }
        self.wheel = None;
        if let Command::History { pane, read } = &command {
            let target = *pane;
            let snapshot = read.clone();
            if !self.enqueue(command) {
                self.app.discard(target, &snapshot);
                return false;
            }
            return true;
        }
        let pane = match &command {
            Command::Send { pane, input } if !matches!(input, protocol::Input::Mouse(_)) => {
                Some(*pane)
            }
            _ => None,
        };
        let admitted = self.enqueue(command);
        if admitted && let Some(pane) = pane.filter(|pane| self.app.focus() == Some(*pane)) {
            let now = Instant::now();
            self.presentation.input(pane, now);
            self.latency.admit(pane, now);
        }
        admitted
    }

    pub(in crate::tui::runner) fn wake(&self) -> Option<Instant> {
        self.wheel
            .as_ref()
            .filter(|burst| burst.queued && self.queue.len() == 1 && self.jobs.len() < 16)?
            .until
    }

    fn scroll(&mut self, key: Key, command: Command) -> bool {
        if Burst::route(&mut self.wheel, key)
            && let Some(tail) = self.queue.back_mut()
        {
            tail.command = command;
        } else if !self.enqueue(command) {
            self.wheel = None;
            return false;
        }
        if self.app.focus() == Some(key.0) {
            self.presentation.cancel();
            self.latency.cancel();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cadence() {
        let key = Key(Id::new(3).unwrap(), Direction::Up, Modifiers::default());
        let now = Instant::now();
        let mut slot = None;
        assert!(!Burst::route(&mut slot, key));
        assert!(!slot.as_mut().unwrap().waiting(now));
        for frame in 0..5 {
            let at = now + flow::refresh::FRAME * frame;
            slot.as_mut().unwrap().sent(at);
            assert!(!Burst::route(&mut slot, key));
            for _ in 0..120 {
                assert!(Burst::route(&mut slot, key));
            }
            let burst = slot.as_mut().unwrap();
            let next = at + flow::refresh::FRAME;
            assert!(burst.waiting(next - Duration::from_nanos(1)));
            assert!(!burst.waiting(next));
        }
    }

    #[test]
    fn boundaries() {
        let pane = Id::new(3).unwrap();
        let plain = Modifiers::default();
        let key = Key(pane, Direction::Up, plain);
        let now = Instant::now();
        for change in [
            Key(pane, Direction::Down, plain),
            Key(Id::new(4).unwrap(), Direction::Up, plain),
            Key(
                pane,
                Direction::Up,
                Modifiers {
                    control: true,
                    ..plain
                },
            ),
        ] {
            let mut slot = Some(Burst::new(key));
            slot.as_mut().unwrap().sent(now);
            assert!(!Burst::route(&mut slot, key));
            assert!(slot.as_mut().unwrap().waiting(now));
            assert!(!Burst::route(&mut slot, change));
            assert!(!slot.as_mut().unwrap().waiting(now));
        }
    }
}
