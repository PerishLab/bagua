use super::*;

#[test]
fn roundtrip() {
    let mut fixture = Fixture::new(3);
    let (first, second, third) = (fixture.panes[0], fixture.panes[1], fixture.panes[2]);
    let session = fixture.session;
    let extent = Extent::new(80, 24).unwrap();
    fixture.submit(Command::Subscribe {
        target: Target::Session(session),
        after: None,
    });
    for pane in [second, third] {
        fixture.submit(Command::Workspace(Operation::Focus(pane)));
        for _ in 0..30 {
            fixture
                .host
                .panes
                .get_mut(&pane)
                .unwrap()
                .engine
                .feed(b"ready\r\n")
                .unwrap();
        }
        fixture.pump();
    }
    let read = fixture.submit(Command::History {
        pane: second,
        read: Read::default(),
    });
    let scope = fixture
        .pump()
        .into_iter()
        .find_map(|message| match message {
            Message::History { request, state } if request == read => Some(state.scope),
            _ => None,
        })
        .unwrap();
    let prior = fixture.host.panes[&second].engine.revision();
    let earlier = fixture.host.panes[&third].engine.revision();

    fixture.submit(Command::Workspace(Operation::Focus(first)));
    fixture.pump();
    let resizes = fixture.host.telemetry().terminal.resizes;
    for rows in [12u16, 24] {
        fixture.submit(Command::Workspace(Operation::Resize {
            session,
            geometry: Geometry::new(80, rows).unwrap(),
        }));
        if rows == 12 {
            fixture
                .host
                .panes
                .get_mut(&third)
                .unwrap()
                .engine
                .feed(b"delta")
                .unwrap();
        }
        let messages = fixture.pump();
        silent(&messages, second);
        silent(&messages, third);
    }
    assert_eq!(fixture.host.telemetry().terminal.resizes, resizes + 2);

    fixture.submit(Command::Workspace(Operation::Focus(second)));
    let revealed = fixture.pump();
    positioned(&revealed, second, extent);
    assert!(revealed.iter().any(|message| matches!(
        message,
        Message::Screen { pane, state } if *pane == second && state.revision > prior
    )));
    let stale = fixture.submit(Command::History {
        pane: second,
        read: Read {
            scope: Some(scope),
            top: Some(0),
            ..Default::default()
        },
    });
    assert!(fixture.pump().iter().any(|message| matches!(
        message,
        Message::Reply(Reply {
            request,
            result: Err(Failure::Baseline),
        }) if *request == stale
    )));

    fixture.submit(Command::Workspace(Operation::Focus(third)));
    let updated = fixture.pump();
    positioned(&updated, third, extent);
    assert!(!updated.iter().any(|message| matches!(
        message,
        Message::Patch { pane, .. } if *pane == third
    )));
    assert!(updated.iter().any(|message| matches!(
        message,
        Message::Screen { pane, state } if *pane == third && state.revision > earlier
    )));
    assert_eq!(fixture.host.telemetry().terminal.resizes, resizes + 2);
}
