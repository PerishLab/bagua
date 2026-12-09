use client::{App, Gesture};
use crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
use protocol::{
    Command, Failure,
    wire::{History, Message, Scope, Screen},
};
use terminal::{Engine, Extent, Key};
use workspace::{Geometry, Id, World};

#[test]
fn coalesce() {
    let extent = Extent::new(80, 12).unwrap();
    let mut world = World::default();
    let created = world.create(Geometry::new(80, 12).unwrap()).unwrap();
    let pane = created.pane;
    let mut app = App::new(Id::new(100).unwrap(), created.session, extent);
    app.catalog(world.snapshot()).unwrap();
    let mut engine = Engine::new(extent, 200).unwrap();
    for index in 0..120 {
        engine
            .feed(format!("line-{index:03}\r\n").as_bytes())
            .unwrap();
    }
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();
    let up = MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    let down = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        ..up
    };
    for count in 1..=4 {
        let commands = app.mouse(up).unwrap();
        let [Command::History { read, .. }] = commands.as_slice() else {
            panic!("unbound scroll expected");
        };
        assert_eq!(read.back, count * 3);
    }
    let commands = app.mouse(down).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("reduced unbound scroll expected");
    };
    assert_eq!(read.back, 9);
    for _ in 0..3 {
        let _ = app.mouse(down).unwrap();
    }
    assert!(!app.current(pane, read));

    let commands = app.mouse(up).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("reopened scroll expected");
    };
    assert_eq!(read.back, 3);
    app.discard(pane, read);
    assert!(!app.current(pane, read));

    let commands = app.mouse(up).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("bound scroll expected");
    };
    app.bind(11, pane, read);
    for _ in 0..5 {
        assert!(app.mouse(up).unwrap().is_empty());
    }
    assert!(app.scrolling().is_none());
    let range = engine.history().range();
    let scope = Scope {
        host: [3; 16],
        pane,
        epoch: engine.epoch(),
    };
    app.accept(Message::History {
        request: 11,
        state: History {
            ticket: read.ticket,
            scope,
            start: range.start,
            next: range.next,
            top: range.next - 3,
            column: 0,
            bytes: range.bytes,
            evicted: range.evicted,
            screen: Screen::from(&engine.snapshot().view(3).unwrap()),
        },
    })
    .unwrap();
    app.accept(Message::Finished {
        request: 11,
        result: Ok(()),
    })
    .unwrap();
    let Some(Command::History { read, .. }) = app.scrolling() else {
        panic!("coalesced follow-up expected");
    };
    assert_eq!(read.top, Some(range.next - 18));
    let _ = app.handle(Gesture::Pan(Key::Right)).unwrap();
    let commands = app.handle(Gesture::Pan(Key::Right)).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("accumulated pan expected");
    };
    assert_eq!(read.top, Some(range.next - 18));
    assert_eq!(read.column, 8);
    app.bind(12, pane, read);
    assert!(app.handle(Gesture::Pan(Key::Right)).unwrap().is_empty());
    let _ = app.mouse(up).unwrap();
    app.accept(Message::Finished {
        request: 12,
        result: Err(Failure::Baseline.into()),
    })
    .unwrap();
    assert!(app.scrolling().is_none());
}

#[test]
fn cancel() {
    let actor = Id::new(100).unwrap();
    let extent = Extent::new(80, 12).unwrap();
    let geometry = Geometry::new(80, 12).unwrap();
    let mut world = World::default();
    let created = world.create(geometry).unwrap();
    world
        .apply(
            actor,
            workspace::Operation::Join {
                session: created.session,
                viewport: geometry,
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
    let pane = created.pane;
    let mut app = App::new(actor, created.session, extent);
    app.catalog(world.snapshot()).unwrap();
    let mut engine = Engine::new(extent, 200).unwrap();
    for index in 0..80 {
        engine
            .feed(format!("line-{index:03}\r\n").as_bytes())
            .unwrap();
    }
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();
    let up = MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    let commands = app.mouse(up).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("initial scroll expected");
    };
    app.bind(21, pane, read);
    app.handle(Gesture::Live).unwrap();
    assert!(app.mouse(up).unwrap().is_empty());
    app.accept(Message::Finished {
        request: 21,
        result: Err(Failure::Baseline.into()),
    })
    .unwrap();
    let Some(Command::History { read, .. }) = app.scrolling() else {
        panic!("post-live buffered scroll expected");
    };
    assert_eq!(read.back, 3);

    app.bind(22, pane, &read);
    assert!(app.mouse(up).unwrap().is_empty());
    world
        .apply(
            Id::new(100).unwrap(),
            workspace::Operation::Resize {
                session: created.session,
                geometry: Geometry::new(100, 12).unwrap(),
            },
        )
        .unwrap();
    app.catalog(world.snapshot()).unwrap();
    app.accept(Message::Finished {
        request: 22,
        result: Ok(()),
    })
    .unwrap();
    let resized = Engine::new(Extent::new(100, 12).unwrap(), 200).unwrap();
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&resized.snapshot()),
    })
    .unwrap();
    assert!(app.scrolling().is_none());
}
