#[test]
fn lease() {
    let mut world = workspace::World::default();
    let created = world
        .create(workspace::Geometry::new(80, 24).unwrap())
        .unwrap();
    let pane = world.pane(created.pane).unwrap();
    let encoded = serde_json::to_value(pane).unwrap();
    assert!(encoded.get("lease").is_none());
    let actor = workspace::Id::new(9).unwrap();
    world
        .apply(
            actor,
            workspace::Operation::Join {
                session: created.session,
                viewport: workspace::Geometry::new(80, 24).unwrap(),
            },
        )
        .unwrap();
    world
        .apply(
            actor,
            workspace::Operation::Acquire {
                session: created.session,
                fixed: None,
            },
        )
        .unwrap();
    world
        .apply(
            actor,
            workspace::Operation::Lock {
                pane: created.pane,
                expires: Some(1),
            },
        )
        .unwrap();
    let encoded = serde_json::to_value(world.pane(created.pane).unwrap()).unwrap();
    assert!(encoded.get("lease").is_some());
    let operations = [
        workspace::Operation::Manage {
            session: created.session,
            viewport: workspace::Geometry::new(80, 24).unwrap(),
            lease: Some(1),
        },
        workspace::Operation::Lock {
            pane: created.pane,
            expires: None,
        },
        workspace::Operation::Unlock {
            pane: created.pane,
            force: true,
        },
    ];
    for operation in operations {
        let value = serde_json::to_value(&operation).unwrap();
        assert_eq!(
            serde_json::from_value::<workspace::Operation>(value).unwrap(),
            operation
        );
    }
}
