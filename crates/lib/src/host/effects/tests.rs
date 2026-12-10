mod roundtrip;

use super::*;
use protocol::{
    Command, Input, Reply,
    wire::{Fault, Message, Program, Read},
};
use std::collections::BTreeMap;
use workspace::Geometry;

struct Fixture {
    host: Host,
    actor: Id,
    session: Id,
    panes: Vec<Id>,
    next: u64,
}

impl Fixture {
    fn new(windows: usize) -> Self {
        let mut host = Host::configured([1; 16], crate::config::History::default()).unwrap();
        let actor = host.connect().unwrap();
        let session = Id::new(1).unwrap();
        let mut fixture = Self {
            host,
            actor,
            session,
            panes: Vec::new(),
            next: 1,
        };
        let viewport = Geometry::new(80, 24).unwrap();
        fixture.submit(Command::create(80, 24).unwrap());
        fixture.submit(Command::Workspace(Operation::Join { session, viewport }));
        fixture.submit(Command::Workspace(Operation::Acquire {
            session,
            fixed: None,
        }));
        for _ in 1..windows {
            fixture.submit(Command::Workspace(Operation::Window(session)));
        }
        fixture.panes = fixture
            .host
            .world
            .session(session)
            .unwrap()
            .windows()
            .map(|window| window.focus())
            .collect();
        fixture
    }

    fn submit(&mut self, command: Command) -> u64 {
        let id = self.next;
        self.next += 1;
        self.host
            .submit(self.actor, Request::identified(id, command).unwrap())
            .unwrap();
        id
    }

    fn step(&mut self) -> Vec<Message> {
        let mut out = Vec::new();
        self.host.tick().unwrap();
        while let Some(bytes) = self.host.output(self.actor) {
            let len = bytes.len();
            out.push(protocol::wire::unpack(&bytes[4..]).unwrap());
            self.host.consume(self.actor, len);
        }
        out
    }

    fn pump(&mut self) -> Vec<Message> {
        (0..4).flat_map(|_| self.step()).collect()
    }
}

fn sleeper() -> Program {
    #[cfg(windows)]
    {
        let mut environment = BTreeMap::new();
        environment.insert("SYSTEMROOT".into(), r"C:\Windows".into());
        environment.insert("WINDIR".into(), r"C:\Windows".into());
        environment.insert("COMSPEC".into(), r"C:\Windows\System32\cmd.exe".into());
        environment.insert("PATH".into(), r"C:\Windows\System32;C:\Windows".into());
        Program {
            executable: r"C:\Windows\System32\cmd.exe".into(),
            arguments: vec!["/c".into(), "more".into()],
            cwd: r"C:\Windows".into(),
            environment,
        }
    }
    #[cfg(not(windows))]
    {
        Program {
            executable: "/bin/sh".into(),
            arguments: vec!["-c".into(), "cat".into()],
            cwd: "/tmp".into(),
            environment: BTreeMap::new(),
        }
    }
}

fn positioned(messages: &[Message], pane: Id, extent: Extent) {
    let catalog = messages
        .iter()
        .position(|m| matches!(m, Message::Catalog(_)))
        .unwrap();
    let screen = messages
        .iter()
        .position(|m| {
            matches!(m, Message::Screen { pane: id, state } if *id == pane && state.extent == extent)
        })
        .unwrap();
    assert!(catalog < screen);
}

fn silent(messages: &[Message], pane: Id) {
    assert!(!messages.iter().any(|m| {
        matches!(m, Message::Screen { pane: id, .. } | Message::Patch { pane: id, .. } if *id == pane)
    }));
}

#[test]
fn deferred() {
    let mut fixture = Fixture::new(5);
    let active = fixture.panes[0];
    let switched = fixture.panes[1];
    let inspected = fixture.panes[2];
    let archived = fixture.panes[3];
    let typed = fixture.panes[4];
    fixture.submit(Command::Workspace(Operation::Focus(active)));
    fixture.submit(Command::Start {
        pane: typed,
        program: sleeper(),
    });
    for _ in 0..30 {
        fixture
            .host
            .panes
            .get_mut(&archived)
            .unwrap()
            .engine
            .feed(b"row\r\n")
            .unwrap();
    }
    let read = fixture.submit(Command::History {
        pane: archived,
        read: Read::default(),
    });
    let scope = fixture
        .pump()
        .into_iter()
        .find_map(|message| match message {
            Message::History { request, state, .. } if request == read => Some(state.scope),
            _ => None,
        })
        .unwrap();

    fixture.submit(Command::Workspace(Operation::Resize {
        session: fixture.session,
        geometry: Geometry::new(80, 12).unwrap(),
    }));
    let resized = Extent::new(80, 12).unwrap();
    let original = Extent::new(80, 24).unwrap();
    assert_eq!(fixture.host.panes[&active].engine.extent(), resized);
    assert_eq!(fixture.host.panes[&switched].engine.extent(), original);
    assert_eq!(fixture.host.panes[&inspected].engine.extent(), original);
    assert_eq!(fixture.host.panes[&archived].engine.extent(), original);
    assert_eq!(fixture.host.panes[&typed].engine.extent(), original);
    assert_eq!(fixture.host.telemetry().terminal.resizes, 1);

    fixture.submit(Command::Inspect(inspected));
    assert_eq!(fixture.host.panes[&inspected].engine.extent(), resized);
    assert_eq!(fixture.host.telemetry().terminal.resizes, 2);
    assert!(fixture.pump().iter().any(|message| matches!(
        message,
        Message::Screen { pane, state } if *pane == inspected && state.extent == resized
    )));

    let stale = fixture.submit(Command::History {
        pane: archived,
        read: Read {
            scope: Some(scope),
            top: Some(0),
            ..Default::default()
        },
    });
    assert_eq!(fixture.host.panes[&archived].engine.extent(), resized);
    assert_eq!(fixture.host.telemetry().terminal.resizes, 3);
    assert!(fixture.pump().iter().any(|message| matches!(
        message,
        Message::Reply(Reply {
            request,
            result: Err(Failure::Baseline),
        }) if *request == stale
    )));

    fixture.submit(Command::Send {
        pane: typed,
        input: Input::Text("x".into()),
    });
    assert_eq!(fixture.host.panes[&typed].engine.extent(), resized);
    assert_eq!(fixture.host.telemetry().terminal.resizes, 4);

    fixture.submit(Command::Workspace(Operation::Focus(switched)));
    assert_eq!(fixture.host.panes[&switched].engine.extent(), resized);
    assert_eq!(fixture.host.telemetry().terminal.resizes, 5);

    fixture.host.terminate().unwrap();
    for _ in 0..50 {
        fixture.host.tick().unwrap();
        if fixture.host.stopped() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn isolation() {
    let mut fixture = Fixture::new(2);
    let (first, second) = (fixture.panes[0], fixture.panes[1]);
    let session = fixture.session;
    fixture.submit(Command::Workspace(Operation::Focus(first)));
    let hidden = fixture.host.panes.get_mut(&second).unwrap();
    hidden.fault = Some(Fault {
        code: "start".into(),
        message: "denied".into(),
    });
    hidden.reported = true;
    fixture.submit(Command::Subscribe {
        target: Target::Session(session),
        after: None,
    });
    let initial = fixture.pump();
    positioned(&initial, first, Extent::new(80, 24).unwrap());
    silent(&initial, second);
    assert!(initial.iter().any(|m| matches!(
        m,
        Message::Process {
            pane,
            fault: Some(fault),
            ..
        } if *pane == second && fault.code == "start"
    )));
    assert!(
        !fixture
            .pump()
            .iter()
            .any(|m| matches!(m, Message::Process { pane, .. } if *pane == second))
    );

    let extent = Extent::new(80, 12).unwrap();
    fixture.submit(Command::Workspace(Operation::Resize {
        session,
        geometry: Geometry::new(80, 12).unwrap(),
    }));
    let resized = fixture.pump();
    positioned(&resized, first, extent);
    silent(&resized, second);

    let hidden = fixture.host.panes.get_mut(&second).unwrap();
    hidden.engine.feed(b"quiet").unwrap();
    hidden.fault = Some(Fault {
        code: "io".into(),
        message: "closed".into(),
    });
    hidden.reported = false;
    let background = fixture.pump();
    silent(&background, second);
    assert!(background.iter().any(|m| matches!(
        m,
        Message::Process {
            pane,
            fault: Some(_),
            ..
        } if *pane == second
    )));

    fixture.submit(Command::Workspace(Operation::Focus(second)));
    let revealed = fixture.pump();
    positioned(&revealed, second, extent);
}

#[test]
fn fairness() {
    let mut fixture = Fixture::new(1);
    let pane = fixture.panes[0];
    let session = fixture.session;
    fixture.submit(Command::Subscribe {
        target: Target::Session(session),
        after: None,
    });
    fixture.pump();

    fixture.submit(Command::Workspace(Operation::Focus(pane)));
    let drained = [fixture.step(), fixture.step()].concat();
    assert!(drained.iter().any(|m| matches!(m, Message::Catalog(_))));
    assert!(!fixture.host.clients[&fixture.actor].catalogue);

    let extent = Extent::new(80, 14).unwrap();
    fixture.submit(Command::Workspace(Operation::Resize {
        session,
        geometry: Geometry::new(80, 14).unwrap(),
    }));
    positioned(&fixture.pump(), pane, extent);

    let seen = (0..8).any(|index| {
        fixture
            .host
            .panes
            .get_mut(&pane)
            .unwrap()
            .engine
            .feed(format!("line-{index}\r\n").as_bytes())
            .unwrap();
        fixture.submit(Command::Workspace(Operation::Focus(pane)));
        fixture
            .step()
            .iter()
            .any(|m| matches!(m, Message::Screen { .. } | Message::Patch { .. }))
    });
    assert!(seen);
}
