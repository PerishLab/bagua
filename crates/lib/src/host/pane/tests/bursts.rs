use super::*;

#[test]
fn bursts() {
    let mut harness = Harness::new();
    let actor = harness.actor;
    let pane = harness.pane;
    harness.feed(b"steady", Instant::now());
    assert_eq!(frames(&harness.tick()), 1);

    harness.resize(5, 12);
    assert_eq!(frames(&harness.tick()), 1);

    let start = Instant::now();
    harness.host.panes.get_mut(&pane).unwrap().resized = Some(start);
    let wiped = start + Duration::from_millis(15);
    let limit = wiped + Duration::from_millis(2500);
    harness.feed(b"\x1b[2Jwiped\r\n", wiped);
    assert!(harness.holding());
    assert_eq!(
        harness.host.panes[&pane].replay.unwrap().until,
        wiped + Duration::from_millis(45)
    );

    let observer = harness.host.connect().unwrap();
    for (id, command) in [
        (
            1,
            Command::Workspace(Operation::Join {
                session: harness.session,
                viewport: Geometry::new(80, 12).unwrap(),
            }),
        ),
        (
            2,
            Command::Subscribe {
                target: Target::Session(harness.session),
                after: None,
            },
        ),
    ] {
        harness
            .host
            .submit(observer, Request::identified(id, command).unwrap())
            .unwrap();
    }
    let observed = harness.pump(&[actor, observer]);
    assert_eq!(frames(&observed[0]), 0);
    assert!(observed[1].iter().any(|message| match message {
        Message::Screen { state, .. } => state.cells[0].text == "s",
        _ => false,
    }));

    harness
        .host
        .panes
        .get_mut(&pane)
        .unwrap()
        .reconcile(wiped + Duration::from_millis(60));
    assert!(!harness.holding());
    assert!(harness.host.panes[&pane].wiped.is_some());
    harness.host.panes.get_mut(&pane).unwrap().staged = None;
    assert_eq!(frames(&harness.pump(&[actor])[0]), 1);
    assert!(harness.host.panes[&pane].staged.is_some());
    assert_eq!(
        harness.host.panes[&pane].staged.as_ref().unwrap().history(),
        0
    );

    let dump = "line\r\n".repeat(16);
    for step in [80u64, 240, 2400] {
        let at = start + Duration::from_millis(step);
        harness.feed(dump.as_bytes(), at);
        let expected = (at + Duration::from_millis(200)).min(limit);
        assert_eq!(harness.host.panes[&pane].replay.unwrap().until, expected);
        assert!(harness.holding());
        assert_eq!(frames(&harness.pump(&[actor])[0]), 0);
    }

    assert!(harness.host.panes[&pane].engine.history().count() > 0);
    assert_eq!(
        harness.host.panes[&pane].staged.as_ref().unwrap().history(),
        0
    );

    harness.feed(dump.as_bytes(), limit);
    assert!(!harness.holding());
    assert!(harness.host.panes[&pane].wiped.is_none());
    assert_eq!(frames(&harness.tick()), 1);
}
