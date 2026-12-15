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
    for _ in 0..2 {
        host.tick().unwrap();
        while let Some(bytes) = host.output(actor) {
            let count = bytes.len();
            host.consume(actor, count);
        }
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
    assert!(legacy.profiles.is_empty() && legacy.inputs.is_empty());
    let start = Instant::now() - Duration::from_millis(30);
    let target = host.panes.get_mut(&pane).unwrap();
    target.admitted((actor, 7), start);
    target.written((actor, 7), start, &mut host.telemetry.pty);
    target
        .ingest(b"x", start + Duration::from_micros(42), &mut host.telemetry)
        .unwrap();
    host.framed(pane, actor, Some(Change::Screen(6)));

    let probe = host.connect().unwrap();
    host.submit(probe, Request::identified(1, Command::Status).unwrap())
        .unwrap();
    let mut seen = false;
    while let Some(bytes) = host.output(probe) {
        let count = bytes.len();
        let message: Message = protocol::wire::unpack(&bytes[4..]).unwrap();
        if let Message::Status { state, .. } = message {
            assert_eq!(state.transitions.len(), TRANSITIONS);
            assert_eq!(state.profiles[0].pane, pane.value());
            assert!(state.profiles[0].published > 0);
            assert!(state.profiles[0].revisions > 0);
            assert_eq!(state.inputs[0].response, 42);
            assert_eq!(state.inputs[0].pane, pane.value());
            assert!(state.inputs[0].screen);
            assert_eq!(
                serde_json::to_value(&state).unwrap()["inputs"][0]["first"],
                42
            );
            seen = true;
        }
        host.consume(probe, count);
    }
    assert!(seen);
}

#[test]
fn expiry() {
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
            Command::Workspace(Operation::Resize {
                session,
                geometry: Geometry::new(40, 6).unwrap(),
            }),
        ),
    ] {
        host.submit(actor, Request::identified(id, command).unwrap())
            .unwrap();
    }
    let started = host.panes[&pane].burst.as_ref().unwrap().started;
    let target = host.panes.get_mut(&pane).unwrap();
    target.record(started + Duration::from_millis(12), 512, [9, 1, 2]);
    target.record(started + Duration::from_millis(2_100), 128, [3, 1, 1]);
    host.tick().unwrap();

    assert!(host.panes[&pane].burst.is_none());
    let list = host.transitions();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].delay, 12);
    assert_eq!(list[0].reads, 1);
    assert_eq!(list[0].bytes, 512);
    assert_eq!(list[0].scrolled, 9);
    assert_eq!(list[0].clears, 1);
    assert_eq!(list[0].rewinds, 2);
}

#[test]
fn echo() {
    let mut host = Host::new();
    let actor = host.connect().unwrap();
    let mut report = protocol::wire::Client::default();
    report.echo.send.record(100);
    report.echo.echo.record(24_000);
    report.echo.wait.record(50);
    report.echo.paint.record(400);
    report.echo.write.record(300);
    report.echo.total.record(24_850);
    report.slow.push(protocol::wire::Slow {
        pane: 7,
        send: 100,
        echo: 24_000,
        wait: 50,
        paint: 400,
        write: 300,
        total: 24_850,
        rows: 3,
        bytes: 256,
        priority: true,
        screen: false,
    });
    host.submit(
        actor,
        Request::identified(1, Command::Observe(Box::new(report.clone()))).unwrap(),
    )
    .unwrap();
    host.submit(actor, Request::identified(2, Command::Status).unwrap())
        .unwrap();
    let mut found = None;
    while let Some(bytes) = host.output(actor) {
        let count = bytes.len();
        let message: Message = protocol::wire::unpack(&bytes[4..]).unwrap();
        if let Message::Status { state, .. } = message {
            found = state.echo;
        }
        host.consume(actor, count);
    }
    let observed = found.unwrap();
    assert_eq!(observed.echo.total.samples, 1);
    assert_eq!(observed.slow, report.slow);
    let oversized = protocol::wire::Client {
        echo: protocol::wire::Echo::default(),
        slow: vec![protocol::wire::Slow::default(); 17],
    };
    assert!(oversized.check().is_err());
}

mod samples;
