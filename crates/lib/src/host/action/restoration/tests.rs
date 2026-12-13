use super::*;
use protocol::wire::{encode, keeper};
use std::{
    collections::BTreeMap,
    fs::{Permissions, set_permissions},
    io::Write,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    thread::{self, JoinHandle},
};
use workspace::{Geometry, Keeper, Manifest, World};

#[test]
fn report() {
    let directory = tempfile::tempdir().unwrap();
    set_permissions(directory.path(), Permissions::from_mode(0o700)).unwrap();
    let root = directory.path().canonicalize().unwrap();
    let mut world = World::default();
    let geometry = Geometry::new(80, 24).unwrap();
    let retired = world.create(geometry).unwrap().pane;
    world.observe(retired, State::Running).unwrap();
    world.observe(retired, State::Exited(Some(0))).unwrap();
    world.finish(retired).unwrap();

    let mut leaves = BTreeMap::new();
    let mut tasks = Vec::new();
    for (name, receipt) in [("current", true), ("legacy", false), ("foreign", true)] {
        let pane = world.create(geometry).unwrap().pane;
        let (mut keeper, task) = greeting(&root.join(name), pane, receipt);
        if name == "foreign" {
            keeper.instance = [2; 16];
        }
        leaves.insert(
            pane,
            Leaf {
                cwd: None,
                keeper: Some(keeper),
            },
        );
        tasks.push(task);
    }
    let pane = world.create(geometry).unwrap().pane;
    leaves.insert(
        pane,
        Leaf {
            cwd: Some("/".into()),
            keeper: None,
        },
    );

    let previous = [4; 16];
    let mut manifest = Manifest::capture(&world, previous, 10, &leaves);
    let actor = Id::new(42).unwrap();
    let source = Id::new(7).unwrap();
    manifest.sessions[1].prior = Some([source, actor]);
    let mut host = Host::new().instanced([5; 16]);
    assert!(host.restoration().is_none());
    host.restore(&manifest, 1).unwrap();
    let peers: Vec<_> = tasks.into_iter().map(|task| task.join().unwrap()).collect();
    let report = host.restoration().unwrap();
    assert_eq!(report.previous, previous);
    assert_eq!(report.sessions.len(), 1);
    let continuity = &report.sessions[0];
    assert_eq!(
        (
            continuity.source,
            continuity.actor,
            continuity.target.value()
        ),
        (source, actor, 4)
    );
    let outcomes: Vec<_> = report
        .panes
        .iter()
        .map(|pane| (pane.pane.value(), pane.attached, pane.receipt))
        .collect();
    assert_eq!(
        outcomes,
        [(3, true, true), (6, true, false), (9, false, false)]
    );
    assert_eq!(
        host.world().pane(Id::new(9).unwrap()).unwrap().state(),
        State::Pending
    );
    assert_eq!(host.saved[&Id::new(12).unwrap()], "/");
    drop(peers);
}

#[test]
fn empty() {
    let previous = [4; 16];
    let manifest = Manifest::capture(&World::default(), previous, 10, &BTreeMap::new());
    let mut host = Host::new();
    host.restore(&manifest, 1).unwrap();
    let report = host.restoration().unwrap();
    assert_eq!(report.previous, previous);
    assert!(report.panes.is_empty());
    assert!(report.sessions.is_empty());
}

fn greeting(path: &Path, pane: Id, receipt: bool) -> (Keeper, JoinHandle<UnixStream>) {
    let listener = UnixListener::bind(path).unwrap();
    let instance = [1; 16];
    let task = thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        let hello = keeper::Event::Hello {
            version: keeper::VERSION,
            capabilities: keeper::Capability::current(),
            pane: pane.value(),
            instance,
            pid: 17,
            exited: None,
            receipt,
        };
        peer.write_all(&encode(&hello, keeper::LIMIT).unwrap())
            .unwrap();
        peer
    });
    let keeper = Keeper {
        path: path.to_str().unwrap().into(),
        instance,
    };
    (keeper, task)
}

fn restore() -> (Host, Continuity, [Id; 2]) {
    let mut world = World::default();
    let viewport = Geometry::new(80, 24).unwrap();
    let session = world.create(viewport).unwrap().session;
    let actor = Id::new(31).unwrap();
    world
        .apply(actor, workspace::Operation::Join { session, viewport })
        .unwrap();
    world
        .apply(
            actor,
            workspace::Operation::Acquire {
                session,
                fixed: None,
            },
        )
        .unwrap();
    let manifest = Manifest::capture(&world, [3; 16], 40, &BTreeMap::new());
    let mut host = Host::new().instanced([4; 16]);
    host.restore(&manifest, 1).unwrap();
    let claim = host.restoration().unwrap().sessions[0];
    let first = host.connect().unwrap();
    let second = host.connect().unwrap();
    for viewer in [first, second] {
        host.operation(
            viewer,
            1,
            workspace::Operation::Join {
                session: claim.target,
                viewport,
            },
        )
        .unwrap();
    }
    (host, claim, [first, second])
}

#[test]
fn continuity() {
    let (mut host, claim, [first, second]) = restore();
    assert!(host.resume(first, 2, [4; 16], claim).is_err());
    assert!(host.resume(first, 3, [6; 16], claim).is_err());
    let mut stale = claim;
    stale.actor = Id::new(32).unwrap();
    assert!(host.resume(first, 4, [3; 16], stale).is_err());
    host.resume(first, 5, [3; 16], claim).unwrap();
    assert_eq!(
        host.world().session(claim.target).unwrap().controller(),
        Some(first)
    );
    assert!(host.resume(second, 6, [3; 16], claim).is_err());
    host.disconnect(first).unwrap();
    assert!(host.resume(second, 7, [3; 16], claim).is_err());
}

#[test]
fn competition() {
    let (mut host, claim, [first, second]) = restore();
    host.operation(
        second,
        2,
        workspace::Operation::Acquire {
            session: claim.target,
            fixed: None,
        },
    )
    .unwrap();
    assert!(host.resume(first, 3, [3; 16], claim).is_err());
    assert_eq!(
        host.world().session(claim.target).unwrap().controller(),
        Some(second)
    );
    host.disconnect(second).unwrap();
    assert!(host.resume(first, 4, [3; 16], claim).is_err());
    assert!(
        host.world()
            .session(claim.target)
            .unwrap()
            .controller()
            .is_none()
    );
}
