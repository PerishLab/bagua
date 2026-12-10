use super::Host;
use protocol::wire::{Telemetry, Transition};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use terminal::Extent;
use workspace::Id;

const TRANSITIONS: usize = 16;
const WINDOW: Duration = Duration::from_millis(2_000);
const IDLE: Duration = Duration::from_millis(500);
const QUIET: Duration = Duration::from_millis(250);

pub(super) fn micros(elapsed: Duration) -> u64 {
    elapsed.as_micros().try_into().unwrap_or(u64::MAX)
}

fn millis(elapsed: Duration) -> u64 {
    elapsed.as_millis().try_into().unwrap_or(u64::MAX)
}

#[derive(Default)]
pub(super) struct Tracker {
    sequence: u64,
    transitions: VecDeque<Transition>,
}

impl Tracker {
    pub fn open(
        &mut self,
        id: Id,
        gap: u64,
        state: ((Extent, u16, bool), (Extent, u16)),
    ) -> Transition {
        let ((before, prior, alternate), (after, current)) = state;
        self.sequence = self.sequence.saturating_add(1);
        let record = Transition {
            sequence: self.sequence,
            pane: id.value(),
            gap,
            width: (before.width(), after.width()),
            height: (before.height(), after.height()),
            cursor: (prior, current, current),
            shifted: prior.saturating_sub(current),
            alternate,
            ..Transition::default()
        };
        if self.transitions.len() >= TRANSITIONS {
            self.transitions.pop_front();
        }
        self.transitions.push_back(record);
        record
    }

    pub fn sync(&mut self, record: Transition) {
        if let Some(slot) = self
            .transitions
            .iter_mut()
            .rev()
            .find(|item| item.sequence == record.sequence)
        {
            *slot = record;
        }
    }

    pub fn snapshot(&self) -> Vec<Transition> {
        self.transitions.iter().copied().collect()
    }
}

pub(super) struct Burst {
    started: Instant,
    updated: Option<Instant>,
    pub record: Transition,
}

impl Burst {
    pub fn new(now: Instant, record: Transition) -> Self {
        Self {
            started: now,
            updated: None,
            record,
        }
    }

    pub fn active(&self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.started);
        if elapsed > WINDOW {
            return false;
        }
        match self.updated {
            Some(last) => now.saturating_duration_since(last) <= QUIET,
            None => elapsed <= IDLE,
        }
    }

    pub fn absorb(&mut self, now: Instant, state: (u64, u16), counts: [u64; 3]) {
        let (bytes, cursor) = state;
        let elapsed = millis(now.saturating_duration_since(self.started));
        if self.record.reads == 0 {
            self.record.delay = elapsed;
        }
        self.record.span = elapsed;
        self.record.reads = self.record.reads.saturating_add(1);
        self.record.bytes = self.record.bytes.saturating_add(bytes);
        self.record.cursor.2 = cursor;
        self.record.scrolled = self.record.scrolled.saturating_add(counts[0]);
        self.record.clears = self.record.clears.saturating_add(counts[1]);
        self.record.rewinds = self.record.rewinds.saturating_add(counts[2]);
        self.updated = Some(now);
    }

    pub fn frame(&mut self) {
        self.record.frames = self.record.frames.saturating_add(1);
    }
}

impl Host {
    pub fn telemetry(&self) -> Telemetry {
        self.telemetry
    }

    pub fn transitions(&self) -> Vec<Transition> {
        self.tracker.snapshot()
    }

    pub(super) fn resized(&mut self, id: Id, before: (Extent, u16, bool), after: (Extent, u16)) {
        let now = Instant::now();
        self.telemetry.terminal.resizes = self.telemetry.terminal.resizes.saturating_add(1);
        if before.0.width() == after.0.width() {
            self.telemetry.terminal.vertical = self.telemetry.terminal.vertical.saturating_add(1);
        }
        let Some(pane) = self.panes.get_mut(&id) else {
            return;
        };
        let gap = pane
            .resized
            .map_or(0, |prior| millis(now.saturating_duration_since(prior)));
        pane.resized = Some(now);
        let record = self.tracker.open(id, gap, (before, after));
        pane.burst = Some(Burst::new(now, record));
    }

    pub(super) fn framed(&mut self, id: Id) {
        let now = Instant::now();
        let Some(pane) = self.panes.get_mut(&id) else {
            return;
        };
        let Some(burst) = &mut pane.burst else {
            return;
        };
        if burst.active(now) {
            burst.frame();
            self.tracker.sync(burst.record);
        } else {
            pane.burst = None;
        }
    }

    pub(crate) fn waited(&mut self, handles: usize, idle: bool) {
        let state = &mut self.telemetry.host;
        state.handles = state.handles.max(handles as u64);
        state.idle = state.idle.saturating_add(u64::from(idle));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{
        Command, Request,
        wire::{Diagnostics, Message, Read},
    };
    use workspace::{Geometry, Operation, Target};

    #[test]
    fn transitions() {
        let mut host = Host::new();
        let actor = host.connect().unwrap();
        let session = Id::new(1).unwrap();
        let pane = Id::new(3).unwrap();
        for (id, command) in [
            (1, Command::create(40, 10).unwrap()),
            (
                2,
                Command::Workspace(Operation::Join {
                    session,
                    viewport: Geometry::new(40, 10).unwrap(),
                }),
            ),
            (
                3,
                Command::Workspace(Operation::Acquire {
                    session,
                    fixed: None,
                }),
            ),
            (
                4,
                Command::Subscribe {
                    target: Target::Session(session),
                    after: None,
                },
            ),
        ] {
            host.submit(actor, Request::identified(id, command).unwrap())
                .unwrap();
        }
        host.panes
            .get_mut(&pane)
            .unwrap()
            .engine
            .feed(b"\x1b[10;1Hbottom\r\nnext")
            .unwrap();
        host.tick().unwrap();
        while let Some(bytes) = host.output(actor) {
            let count = bytes.len();
            host.consume(actor, count);
        }

        host.submit(
            actor,
            Request::identified(
                5,
                Command::Workspace(Operation::Resize {
                    session,
                    geometry: Geometry::new(40, 6).unwrap(),
                }),
            )
            .unwrap(),
        )
        .unwrap();
        let started = host.panes[&pane].burst.as_ref().unwrap().started;
        host.panes
            .get_mut(&pane)
            .unwrap()
            .burst
            .as_mut()
            .unwrap()
            .absorb(started + Duration::from_millis(12), (512, 5), [9, 1, 2]);
        host.tracker
            .sync(host.panes[&pane].burst.as_ref().unwrap().record);
        host.tick().unwrap();
        host.tick().unwrap();
        while let Some(bytes) = host.output(actor) {
            let count = bytes.len();
            host.consume(actor, count);
        }

        host.submit(
            actor,
            Request::identified(
                6,
                Command::History {
                    pane,
                    read: Read {
                        ticket: 1,
                        scope: None,
                        top: None,
                        back: 4,
                        column: 0,
                    },
                },
            )
            .unwrap(),
        )
        .unwrap();
        host.tick().unwrap();

        let telemetry = host.telemetry();
        assert_eq!(telemetry.terminal.resizes, 1);
        assert_eq!(telemetry.terminal.vertical, 1);
        assert_eq!(telemetry.terminal.openings, 1);
        let list = host.transitions();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].pane, 3);
        assert_eq!(list[0].width, (40, 40));
        assert_eq!(list[0].height, (10, 6));
        assert_eq!(list[0].cursor, (9, 5, 5));
        assert_eq!(list[0].shifted, 4);
        assert_eq!(list[0].delay, 12);
        assert_eq!(list[0].bytes, 512);
        assert_eq!(list[0].reads, 1);
        assert_eq!(list[0].frames, 1);
        assert_eq!(list[0].scrolled, 9);
        assert_eq!(list[0].clears, 1);
        assert_eq!(list[0].rewinds, 2);

        for step in 0..20 {
            let rows = if step % 2 == 0 { 7 } else { 8 };
            host.submit(
                actor,
                Request::identified(
                    10 + step,
                    Command::Workspace(Operation::Resize {
                        session,
                        geometry: Geometry::new(40, rows).unwrap(),
                    }),
                )
                .unwrap(),
            )
            .unwrap();
        }
        assert_eq!(host.transitions().len(), TRANSITIONS);
        assert_eq!(host.transitions()[0].sequence, 6);

        let legacy: Diagnostics = serde_json::from_str(
            r#"{"instance":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"clients":1,"sessions":1,"panes":1,"draining":false}"#,
        )
        .unwrap();
        assert!(legacy.transitions.is_empty());

        let probe = host.connect().unwrap();
        host.submit(probe, Request::identified(1, Command::Status).unwrap())
            .unwrap();
        let mut seen = false;
        while let Some(bytes) = host.output(probe) {
            let count = bytes.len();
            let message: Message = protocol::wire::unpack(&bytes[4..]).unwrap();
            if let Message::Status { state, .. } = message {
                assert_eq!(state.transitions.len(), TRANSITIONS);
                seen = true;
            }
            host.consume(probe, count);
        }
        assert!(seen);
    }
}
