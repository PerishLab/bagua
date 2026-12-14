mod bursts;
use super::super::Host;
use protocol::{Command, Request, wire::Message};
use std::time::{Duration, Instant};
use workspace::{Geometry, Id, Operation, Target};

struct Harness {
    host: Host,
    actor: Id,
    session: Id,
    pane: Id,
}

impl Harness {
    fn new() -> Self {
        let mut host = Host::new();
        let actor = host.connect().unwrap();
        let session = Id::new(1).unwrap();
        let pane = Id::new(3).unwrap();
        for (id, command) in [
            (1, Command::create(80, 24).unwrap()),
            (
                2,
                Command::Workspace(Operation::Join {
                    session,
                    viewport: Geometry::new(80, 24).unwrap(),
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
        let mut harness = Self {
            host,
            actor,
            session,
            pane,
        };
        harness.pump(&[actor]);
        harness
    }

    fn drain(&mut self, actor: Id) -> Vec<Message> {
        let mut out = Vec::new();
        while let Some(bytes) = self.host.output(actor) {
            let count = bytes.len();
            out.push(protocol::wire::unpack(&bytes[4..]).unwrap());
            self.host.consume(actor, count);
        }
        out
    }

    fn pump(&mut self, actors: &[Id]) -> Vec<Vec<Message>> {
        let mut out = vec![Vec::new(); actors.len()];
        for _ in 0..4 {
            self.host.tick().unwrap();
            for (index, actor) in actors.iter().enumerate() {
                out[index].extend(self.drain(*actor));
            }
        }
        out
    }

    fn resize(&mut self, id: u64, rows: u16) {
        self.host
            .submit(
                self.actor,
                Request::identified(
                    id,
                    Command::Workspace(Operation::Resize {
                        session: self.session,
                        geometry: Geometry::new(80, rows).unwrap(),
                    }),
                )
                .unwrap(),
            )
            .unwrap();
    }

    fn feed(&mut self, bytes: &[u8], now: Instant) {
        let mut telemetry = self.host.telemetry;
        self.host
            .panes
            .get_mut(&self.pane)
            .unwrap()
            .ingest(bytes, now, &mut telemetry)
            .unwrap();
        self.host.telemetry = telemetry;
    }

    fn tick(&mut self) -> Vec<Message> {
        let actor = self.actor;
        self.pump(&[actor]).pop().unwrap()
    }

    fn expire(&mut self) {
        self.host
            .panes
            .get_mut(&self.pane)
            .unwrap()
            .replay
            .as_mut()
            .unwrap()
            .until = Instant::now();
    }

    fn holding(&self) -> bool {
        self.host.panes[&self.pane].holding()
    }
}

fn frames(messages: &[Message]) -> usize {
    messages
        .iter()
        .filter(|m| matches!(m, Message::Screen { .. } | Message::Patch { .. }))
        .count()
}

#[test]
fn replay() {
    let mut harness = Harness::new();
    let actor = harness.actor;
    let pane = harness.pane;
    let observer = harness.host.connect().unwrap();
    harness
        .host
        .submit(
            observer,
            Request::identified(
                1,
                Command::Workspace(Operation::Join {
                    session: harness.session,
                    viewport: Geometry::new(80, 24).unwrap(),
                }),
            )
            .unwrap(),
        )
        .unwrap();
    harness.pump(&[actor, observer]);

    harness.resize(5, 12);
    assert!(!harness.holding());
    assert!(harness.host.deadline().is_none());
    assert_eq!(frames(&harness.pump(&[actor])[0]), 1);

    let now = Instant::now();
    harness.feed(b"\x1b[2J\x1b[3Jfirst\r\n", now);
    assert!(harness.holding());
    let first = harness.host.deadline().unwrap();
    assert_eq!(first, now + Duration::from_millis(45));
    assert_eq!(Some(first), harness.host.panes[&pane].release());
    assert_eq!(frames(&harness.pump(&[actor])[0]), 0);
    assert_eq!(harness.host.telemetry().terminal.coalesced, 1);

    harness
        .host
        .submit(
            observer,
            Request::identified(2, Command::Inspect(pane)).unwrap(),
        )
        .unwrap();
    let inspected = harness.pump(&[actor, observer]);
    assert_eq!(frames(&inspected[0]), 0);
    assert!(
        inspected[1]
            .iter()
            .any(|m| matches!(m, Message::Screen { .. }))
    );
    assert!(
        inspected[1]
            .iter()
            .any(|m| matches!(m, Message::Process { .. }))
    );

    harness.feed(b"second\r\n", now + Duration::from_millis(20));
    let extended = harness.host.deadline().unwrap();
    assert!(extended > first);
    assert_eq!(frames(&harness.pump(&[actor])[0]), 0);
    assert_eq!(harness.host.telemetry().terminal.coalesced, 2);

    harness.expire();
    let released = harness.tick();
    assert!(!harness.holding());
    assert!(harness.host.deadline().is_none());
    assert_eq!(frames(&released), 1);
    assert_eq!(harness.host.telemetry().terminal.coalesced, 2);
}

#[test]
fn ceiling() {
    let mut harness = Harness::new();
    let pane = harness.pane;
    harness.resize(5, 12);
    assert_eq!(frames(&harness.tick()), 1);

    let start = Instant::now();
    harness.host.panes.get_mut(&pane).unwrap().resized = Some(start);
    harness.feed(b"\x1b[2Jstart\r\n", start);
    let limit = harness.host.panes[&pane].replay.unwrap().limit;
    assert_eq!(limit, start + Duration::from_millis(2500));

    for step in 1..=62 {
        harness.feed(b"chunk\r\n", start + Duration::from_millis(step * 40));
    }
    assert_eq!(harness.host.panes[&pane].replay.unwrap().until, limit);
    assert!(harness.host.deadline().is_some());

    harness.feed(b"final\r\n", start + Duration::from_millis(2500));
    assert!(!harness.holding());
    assert!(harness.host.deadline().is_none());
    assert_eq!(frames(&harness.tick()), 1);
}

#[test]
fn bypasses() {
    let mut harness = Harness::new();

    harness.resize(5, 14);
    assert_eq!(frames(&harness.tick()), 1);
    harness.feed(b"prompt> ", Instant::now());
    assert!(!harness.holding());
    assert!(harness.host.deadline().is_none());
    assert_eq!(frames(&harness.tick()), 1);
    assert_eq!(harness.host.telemetry().terminal.coalesced, 0);

    harness.resize(6, 13);
    assert_eq!(frames(&harness.tick()), 1);
    harness.feed(b"\x1b[?2026h\x1b[2Jframed\x1b[?2026l", Instant::now());
    assert!(!harness.holding());
    assert!(harness.host.deadline().is_none());
    assert_eq!(frames(&harness.tick()), 1);
    harness.feed(b"\x1b[2Jagain", Instant::now());
    assert!(!harness.holding());
    assert_eq!(frames(&harness.tick()), 1);

    harness.feed(b"\x1b[?1049h", Instant::now());
    harness.tick();
    harness.resize(7, 12);
    assert_eq!(frames(&harness.tick()), 1);
    harness.feed(b"\x1b[2Jalt", Instant::now());
    assert!(!harness.holding());
    assert!(harness.host.deadline().is_none());
    assert_eq!(frames(&harness.tick()), 1);

    harness.feed(b"\x1b[?1049l", Instant::now());
    harness.tick();
    harness.resize(8, 11);
    assert_eq!(frames(&harness.tick()), 1);
    harness.feed(b"\x1bcreset", Instant::now());
    assert!(harness.holding());
    harness.resize(9, 10);
    assert!(!harness.holding());
    assert_eq!(frames(&harness.tick()), 1);

    harness.feed(b"\x1b[2Jheld", Instant::now());
    assert!(harness.holding());
    harness.feed(b"\x1b[?1049h", Instant::now());
    assert!(!harness.holding());
    assert_eq!(frames(&harness.tick()), 1);

    harness.feed(b"\x1b[?1049l", Instant::now());
    harness.tick();
    harness.resize(10, 9);
    assert_eq!(frames(&harness.tick()), 1);
    harness.feed(b"\x1b[2Jlate", Instant::now() + Duration::from_millis(501));
    assert!(!harness.holding());
    assert_eq!(frames(&harness.tick()), 1);

    harness.resize(11, 8);
    assert_eq!(frames(&harness.tick()), 1);
    harness.feed(b"\x1b[2Jeof", Instant::now());
    assert!(harness.holding());
    harness.host.panes.get_mut(&harness.pane).unwrap().eof = true;
    assert!(!harness.holding());
    assert!(harness.host.deadline().is_none());
    assert_eq!(frames(&harness.tick()), 1);
}

#[test]
fn immediate() {
    let mut harness = Harness::new();
    let pane = harness.pane;
    harness.feed(b"before", Instant::now());
    assert_eq!(frames(&harness.tick()), 1);

    harness.resize(5, 12);
    let now = Instant::now();
    harness.feed(b"\x1b[2Jreplay", now);
    assert!(harness.holding());
    let first = harness.tick();
    assert_eq!(frames(&first), 1);
    let live = harness.host.panes[&pane].engine.revision();
    assert!(first.iter().any(|message| match message {
        Message::Screen { state, .. } => state.extent.height() == 12 && state.revision < live,
        _ => false,
    }));
    assert!(harness.holding());
    assert_eq!(harness.host.telemetry().terminal.coalesced, 1);

    harness.feed(b"\r\nmore", now + Duration::from_millis(20));
    assert_eq!(frames(&harness.tick()), 0);
    assert_eq!(harness.host.telemetry().terminal.coalesced, 2);

    harness.expire();
    let settled = harness.tick();
    assert_eq!(frames(&settled), 1);
    assert!(!harness.holding());
    assert!(harness.host.deadline().is_none());
}

#[test]
fn alternate() {
    let mut harness = Harness::new();
    let pane = harness.pane;
    harness.resize(5, 12);
    assert_eq!(frames(&harness.tick()), 1);

    harness.feed(b"\x1b[?1049h\x1b[2J\x1b[?1049l", Instant::now());
    assert!(!harness.host.panes[&pane].engine.modes().alternate);
    assert!(!harness.holding());
    assert!(harness.host.deadline().is_none());
    assert_eq!(frames(&harness.tick()), 1);
    assert_eq!(harness.host.telemetry().terminal.coalesced, 0);
}
