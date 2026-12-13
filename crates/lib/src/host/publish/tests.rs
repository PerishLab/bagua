use super::*;
use protocol::{Command, Request};
use workspace::{Geometry, Operation};

fn drain(host: &mut Host, actor: Id) -> Vec<Message> {
    let mut out = Vec::new();
    while let Some(bytes) = host.output(actor) {
        let len = bytes.len();
        out.push(protocol::wire::unpack(&bytes[4..]).unwrap());
        host.consume(actor, len);
    }
    out
}

#[cfg(target_os = "linux")]
#[test]
fn describing() {
    use protocol::wire::{self, keeper};
    use std::{io::Write, os::unix::net::UnixListener, time::Duration};
    let directory = tempfile::tempdir().unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = directory.path().canonicalize().unwrap().join("keeper.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let instance = [7; 16];
    let (release, delay) = std::sync::mpsc::channel();
    let (keep, done) = std::sync::mpsc::channel();
    let (notify, sent) = std::sync::mpsc::channel();
    let task = std::thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        let hello = keeper::Event::Hello {
            version: keeper::VERSION,
            capabilities: keeper::Capability::current(),
            pane: 3,
            instance,
            pid: 17,
            exited: None,
            receipt: false,
        };
        peer.write_all(&wire::encode(&hello, keeper::LIMIT).unwrap())
            .unwrap();
        if delay.recv_timeout(Duration::from_secs(2)).is_ok() {
            let foreground = wire::Foreground {
                pid: 17,
                session: 0,
                started: 1,
                command: "probe".into(),
                cwd: "/".into(),
            };
            let result = keeper::Event::Context(Ok(foreground));
            peer.write_all(&wire::encode(&result, keeper::LIMIT).unwrap())
                .unwrap();
            notify.send(()).unwrap();
            let _ = done.recv_timeout(Duration::from_secs(2));
        }
    });
    let client = crate::keeper::Client::attach(&path, instance, Duration::from_secs(2)).unwrap();
    let mut host = Host::new();
    let actor = host.connect().unwrap();
    let pane = Id::new(3).unwrap();
    for (id, command) in [
        (1, Command::create(80, 24).unwrap()),
        (
            2,
            Command::Workspace(Operation::Join {
                session: Id::new(1).unwrap(),
                viewport: Geometry::new(80, 24).unwrap(),
            }),
        ),
    ] {
        host.submit(actor, Request::identified(id, command).unwrap())
            .unwrap();
    }
    host.panes.get_mut(&pane).unwrap().process = Some(crate::keeper::Runner::Kept(client));
    host.world.observe(pane, workspace::State::Running).unwrap();
    host.submit(
        actor,
        Request::identified(3, Command::Describe(pane)).unwrap(),
    )
    .unwrap();
    host.tick().unwrap();
    assert!(host.pending(actor));
    host.submit(actor, Request::identified(4, Command::Status).unwrap())
        .unwrap();
    assert!(drain(&mut host, actor).iter().any(|message| matches!(message,
        Message::Status { request: 4, state } if state.telemetry.as_ref().is_some_and(|metrics| metrics.host.ticks == 1)
    )));
    release.send(()).unwrap();
    sent.recv_timeout(Duration::from_secs(2)).unwrap();
    host.tick().unwrap();
    keep.send(()).unwrap();
    task.join().unwrap();
    assert!(
        drain(&mut host, actor)
            .iter()
            .any(|message| matches!(message, Message::Context { request: 3, .. }))
    );
    assert!(!host.pending(actor));
}

#[test]
fn synchronized() {
    let mut host = Host::new();
    let actor = host.connect().unwrap();
    let pane = Id::new(3).unwrap();
    for (id, command) in [
        (1, Command::create(80, 24).unwrap()),
        (
            2,
            Command::Workspace(Operation::Join {
                session: Id::new(1).unwrap(),
                viewport: Geometry::new(80, 24).unwrap(),
            }),
        ),
        (
            3,
            Command::Subscribe {
                target: Target::Pane(pane),
                after: None,
            },
        ),
    ] {
        host.submit(actor, Request::identified(id, command).unwrap())
            .unwrap();
    }
    host.tick().unwrap();
    drain(&mut host, actor);
    let target = host.panes.get_mut(&pane).unwrap();
    target.engine.feed(b"\x1b[?2026hpartial").unwrap();
    target.held = Some(std::time::Instant::now() + std::time::Duration::from_secs(1));
    host.tick().unwrap();
    assert!(
        !drain(&mut host, actor)
            .iter()
            .any(|m| matches!(m, Message::Screen { .. } | Message::Patch { .. }))
    );
    let target = host.panes.get_mut(&pane).unwrap();
    target.engine.feed(b" complete\x1b[?2026l").unwrap();
    target.held = None;
    host.tick().unwrap();
    assert!(
        drain(&mut host, actor)
            .iter()
            .any(|m| matches!(m, Message::Screen { .. } | Message::Patch { .. }))
    );
    let target = host.panes.get_mut(&pane).unwrap();
    target.engine.feed(b"\x1b[?2026hstuck").unwrap();
    target.held = Some(std::time::Instant::now());
    host.tick().unwrap();
    assert!(
        drain(&mut host, actor)
            .iter()
            .any(|m| matches!(m, Message::Screen { .. } | Message::Patch { .. }))
    );
}

fn pump(host: &mut Host, actors: &[Id]) -> Vec<Vec<Message>> {
    let mut out = vec![Vec::new(); actors.len()];
    for _ in 0..4 {
        host.tick().unwrap();
        for (index, actor) in actors.iter().enumerate() {
            out[index].extend(drain(host, *actor));
        }
    }
    out
}

#[test]
fn incremental() {
    let mut host = Host::new();
    let first = host.connect().unwrap();
    let second = host.connect().unwrap();
    let session = Id::new(1).unwrap();
    let pane = Id::new(3).unwrap();
    let geometry = Geometry::new(80, 24).unwrap();
    for (id, command) in [
        (1, Command::create(80, 24).unwrap()),
        (
            2,
            Command::Workspace(Operation::Join {
                session,
                viewport: geometry,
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
        host.submit(first, Request::identified(id, command).unwrap())
            .unwrap();
    }
    host.submit(
        second,
        Request::identified(
            1,
            Command::Workspace(Operation::Join {
                session,
                viewport: geometry,
            }),
        )
        .unwrap(),
    )
    .unwrap();
    let initial = &pump(&mut host, &[first, second])[0];
    assert!(initial.iter().any(|m| matches!(m, Message::Screen { .. })));
    assert_eq!(
        initial
            .iter()
            .filter(|m| matches!(m, Message::Process { .. }))
            .count(),
        1
    );

    host.panes
        .get_mut(&pane)
        .unwrap()
        .engine
        .feed(b"delta")
        .unwrap();
    host.submit(
        second,
        Request::identified(
            2,
            Command::Subscribe {
                target: Target::Session(session),
                after: None,
            },
        )
        .unwrap(),
    )
    .unwrap();
    let round = pump(&mut host, &[first, second]);
    let next = &round[0];
    let joined = &round[1];
    assert!(next.iter().any(|m| matches!(m, Message::Patch { .. })));
    assert!(!next.iter().any(|m| matches!(m, Message::Process { .. })));
    assert!(joined.iter().any(|m| matches!(m, Message::Screen { .. })));
    assert_eq!(
        joined
            .iter()
            .filter(|m| matches!(m, Message::Process { .. }))
            .count(),
        1
    );

    host.submit(
        first,
        Request::identified(5, Command::Inspect(pane)).unwrap(),
    )
    .unwrap();
    let inspected = &pump(&mut host, &[first])[0];
    assert!(
        inspected
            .iter()
            .any(|m| matches!(m, Message::Screen { .. }))
    );
    assert!(
        inspected
            .iter()
            .any(|m| matches!(m, Message::Process { .. }))
    );
}
