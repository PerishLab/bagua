use std::collections::BTreeMap;
use workspace::{
    Axis, Edge, FORMAT, Geometry, Id, Manifest, Operation, Ratio, Split, State, World,
};

#[test]
fn roundtrip() {
    let mut world = World::default();
    let actor = Id::new(100).unwrap();
    let geom = Geometry::new(100, 30).unwrap();
    let created = world.named(geom, "work".into()).unwrap();
    world.anchor(created.session, "/original".into()).unwrap();
    world.anchor(created.session, "/another".into()).unwrap();
    world
        .apply(
            actor,
            Operation::Join {
                session: created.session,
                viewport: geom,
            },
        )
        .unwrap();
    world
        .apply(
            actor,
            Operation::Acquire {
                session: created.session,
                fixed: None,
            },
        )
        .unwrap();
    world
        .apply(
            actor,
            Operation::Decorate {
                session: created.session,
                enabled: true,
                edge: Edge::Bottom,
            },
        )
        .unwrap();
    world
        .apply(
            actor,
            Operation::Split {
                pane: created.pane,
                split: Split {
                    axis: Axis::Columns,
                    ratio: Ratio::new(500).unwrap(),
                },
            },
        )
        .unwrap();
    let mut leaves = BTreeMap::new();
    leaves.insert(
        created.pane,
        workspace::Leaf {
            cwd: Some(r"C:\work\alpha".into()),
            keeper: Some(workspace::Keeper {
                path: r"C:\work\pane-3.sock".into(),
                instance: [9; 16],
            }),
        },
    );
    let manifest = Manifest::capture(&world, [7; 16], 1000, &leaves);
    assert_eq!(manifest.version, FORMAT);
    assert!(manifest.validate(1001).is_err());
    let (restored, meta) = manifest.restore(999).unwrap();
    let snap = restored.snapshot();
    let session = snap.sessions().next().unwrap();
    assert_eq!(session.name(), "work");
    assert_eq!(restored.origin(session.id()), Some("/original"));
    assert!(session.controller().is_none());
    assert!(session.header());
    assert_eq!(session.edge(), Edge::Bottom);
    let window = session.windows().next().unwrap();
    assert_eq!(window.panes().count(), 2);
    assert!(window.panes().all(|p| p.state() == State::Pending));
    assert!(meta.values().any(|leaf| {
        leaf.cwd.as_deref() == Some(r"C:\work\alpha")
            && leaf
                .keeper
                .as_ref()
                .is_some_and(|k| k.instance == [9; 16] && k.path == r"C:\work\pane-3.sock")
    }));
}
