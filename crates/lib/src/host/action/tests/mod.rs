mod mock;

use super::*;
use mock::{Mock, prepare};
use protocol::{
    Input,
    wire::{Policy, keeper},
};
use std::time::{Duration, Instant};
use workspace::{Geometry, Operation};

fn run(host: &mut Host, actor: Id, start: u64, commands: impl IntoIterator<Item = Command>) {
    for (offset, command) in commands.into_iter().enumerate() {
        host.submit(
            actor,
            Request::identified(start + offset as u64, command).unwrap(),
        )
        .unwrap();
    }
}

fn work(operation: Operation) -> Command {
    Command::Workspace(operation)
}

#[test]
fn handoff() {
    let dir = tempfile::tempdir().unwrap();
    let root = prepare(dir.path());
    let socket = root.join("host.sock");
    let mut host = Host::new().bound(socket.clone()).instanced([3; 16]);
    let actor = host.connect().unwrap();
    let session = Id::new(1).unwrap();
    let initial = Geometry::new(80, 24).unwrap();
    let reduced = Geometry::new(80, 12).unwrap();
    run(
        &mut host,
        actor,
        1,
        [
            Command::create(80, 24).unwrap(),
            work(Operation::Join {
                session,
                viewport: initial,
            }),
            work(Operation::Acquire {
                session,
                fixed: None,
            }),
            work(Operation::Window(session)),
            work(Operation::Window(session)),
            work(Operation::Window(session)),
        ],
    );
    let panes: [Id; 4] = host
        .world
        .session(session)
        .unwrap()
        .windows()
        .map(|window| window.focus())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let [active, focused, inspected, typed] = panes;
    run(&mut host, actor, 7, [work(Operation::Focus(active))]);
    let mocks = [
        ("active.sock", active, 1),
        ("focused.sock", focused, 2),
        ("inspected.sock", inspected, 3),
        ("typed.sock", typed, 4),
    ]
    .map(|(name, pane, tag)| Mock::spawn(root.join(name), pane, [tag; 16]));
    let mut clients = mocks.each_ref().map(Mock::attach);
    for _ in 0..24 {
        let _ = clients[1].write(&[b'x'; 4096]);
    }
    for (pane, client) in panes.into_iter().zip(clients) {
        host.panes.get_mut(&pane).unwrap().process = Some(crate::keeper::Runner::Kept(client));
        host.world.observe(pane, workspace::State::Running).unwrap();
    }
    run(
        &mut host,
        actor,
        8,
        [work(Operation::Resize {
            session,
            geometry: reduced,
        })],
    );
    let start = Instant::now();
    run(
        &mut host,
        actor,
        9,
        [Command::Drain {
            manifest: Some(Policy::Retain),
        }],
    );
    assert!(start.elapsed() < Duration::from_millis(150));
    for hidden in [focused, inspected, typed] {
        assert_eq!(
            host.panes[&hidden].engine.extent(),
            terminal::Extent::new(80, 24).unwrap()
        );
    }
    for mock in &mocks {
        mock.release();
    }

    let now = crate::manifest::now();
    let manifest = crate::manifest::take(&socket, now).unwrap().unwrap();
    let mut replacement = Host::new().bound(socket).instanced([5; 16]);
    replacement.restore(&manifest, now).unwrap();
    let resized = Some(keeper::Request::Resize {
        columns: 80,
        rows: 12,
    });
    assert!(replacement.panes[&active].aligned);
    assert_eq!(mocks[0].next(Duration::from_secs(2)), resized);
    for (index, hidden) in [(1, focused), (2, inspected), (3, typed)] {
        assert!(!replacement.panes[&hidden].aligned);
        assert_eq!(mocks[index].next(Duration::from_millis(40)), None);
    }
    assert!(replacement.transitions().is_empty());

    let peer = replacement.connect().unwrap();
    run(
        &mut replacement,
        peer,
        1,
        [
            work(Operation::Join {
                session,
                viewport: reduced,
            }),
            work(Operation::Acquire {
                session,
                fixed: None,
            }),
            work(Operation::Focus(focused)),
        ],
    );
    assert!(replacement.panes[&focused].aligned);
    assert_eq!(mocks[1].next(Duration::from_secs(2)), resized);
    assert!(!replacement.panes[&inspected].aligned);
    run(&mut replacement, peer, 4, [Command::Inspect(inspected)]);
    assert!(replacement.panes[&inspected].aligned);
    assert_eq!(mocks[2].next(Duration::from_secs(2)), resized);
    assert!(!replacement.panes[&typed].aligned);
    run(
        &mut replacement,
        peer,
        5,
        [Command::Send {
            pane: typed,
            input: Input::Text("hi".into()),
        }],
    );
    assert!(replacement.panes[&typed].aligned);
    assert_eq!(mocks[3].next(Duration::from_secs(2)), resized);
    assert!(replacement.transitions().is_empty());

    drop(replacement);
    for (index, mock) in mocks.into_iter().enumerate() {
        let got = mock.finish();
        assert_eq!(
            got,
            if index == 0 {
                vec![(80, 12)]
            } else {
                Vec::new()
            }
        );
    }
}

#[test]
fn expire() {
    let mut host = Host::new();
    let actor = host.connect().unwrap();
    let session = Id::new(1).unwrap();
    let pane = Id::new(3).unwrap();
    let viewport = Geometry::new(80, 24).unwrap();
    run(
        &mut host,
        actor,
        1,
        [
            Command::create(80, 24).unwrap(),
            work(Operation::Join { session, viewport }),
            work(Operation::Acquire {
                session,
                fixed: None,
            }),
            work(Operation::Lock {
                pane,
                expires: Some(1),
            }),
        ],
    );
    assert!(host.world.pane(pane).unwrap().lease().is_some());
    host.tick().unwrap();
    assert!(host.world.pane(pane).unwrap().lease().is_none());
    let delegate = host.connect().unwrap();
    run(
        &mut host,
        delegate,
        1,
        [work(Operation::Manage {
            session,
            viewport,
            lease: None,
        })],
    );
    host.submit(
        delegate,
        Request::identified(
            2,
            Command::Start {
                pane,
                program: protocol::wire::Program {
                    executable: "/bin/true".into(),
                    cwd: "/".into(),
                    arguments: Vec::new(),
                    environment: Default::default(),
                },
            },
        )
        .unwrap(),
    )
    .unwrap();
    assert!(!host.launches.contains_key(&pane));
}
