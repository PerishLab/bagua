mod scrolling;

use client::{App, Decor, Gesture, Header, Line, Status};
use protocol::{
    Command, Failure, Input, Reply,
    wire::{FRAME, History, Message, Scope, Screen, encode},
};
use std::time::{Duration, Instant, UNIX_EPOCH};
use terminal::{Engine, Extent, Key};
use workspace::{Geometry, Id, World};

#[test]
fn refusal() {
    let extent = Extent::new(80, 24).unwrap();
    let mut world = World::default();
    let created = world.create(Geometry::new(80, 24).unwrap()).unwrap();
    let pane = created.pane;
    let mut app = App::new(Id::new(100).unwrap(), created.session, extent);
    app.catalog(world.snapshot()).unwrap();
    let mut engine = Engine::new(extent, 50).unwrap();
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();

    let commands = app.handle(Gesture::History(-1)).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("history read expected");
    };
    app.bind(8, pane, read);
    app.accept(Message::Reply(Reply {
        request: 8,
        result: Err(Failure::Baseline),
    }))
    .unwrap();
    let frame = String::from_utf8(app.draw().unwrap()).unwrap();
    assert!(frame.contains("No scrollback retained in this pane"));

    for _ in 0..50 {
        engine.feed(b"line\r\n").unwrap();
    }
    let commands = app.handle(Gesture::History(-1)).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("history retry expected");
    };
    app.bind(9, pane, read);
    let range = engine.history().range();
    app.accept(Message::History {
        request: 9,
        state: History {
            ticket: read.ticket,
            scope: Scope {
                host: [1; 16],
                pane,
                epoch: engine.epoch(),
            },
            start: range.start,
            next: range.next,
            top: range.next - 1,
            column: 0,
            bytes: range.bytes,
            evicted: range.evicted,
            screen: Screen::from(&engine.snapshot().view(1).unwrap()),
        },
    })
    .unwrap();
    assert!(app.history(pane).is_some());
    let commands = app.handle(Gesture::History(-1)).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("scoped history read expected");
    };
    assert!(read.scope.is_some());
    app.bind(10, pane, read);
    app.accept(Message::Finished {
        request: 10,
        result: Err(Failure::Baseline.into()),
    })
    .unwrap();
    assert!(app.history(pane).is_none());
    let frame = String::from_utf8(app.draw().unwrap()).unwrap();
    assert!(frame.contains("History expired. Scroll up to reopen"));
}

#[test]
fn frames() {
    for width in [80, 160] {
        let extent = Extent::new(width, 24).unwrap();
        let mut engine = Engine::new(extent, 50_000).unwrap();
        let line = format!("{}\r\n", "x".repeat(usize::from(width)));
        for _ in 0..50_023 {
            engine.feed(line.as_bytes()).unwrap();
        }
        let mut world = World::default();
        let created = world.create(Geometry::new(width, 24).unwrap()).unwrap();
        let mut app = App::new(Id::new(100).unwrap(), created.session, extent);
        app.catalog(world.snapshot()).unwrap();
        let pane = Id::new(3).unwrap();
        let live = Message::Screen {
            pane,
            state: Screen::from(&engine.snapshot()),
        };
        let baseline = encode(&live, FRAME).unwrap().len();
        app.accept(live).unwrap();
        let commands = app.handle(Gesture::History(-1)).unwrap();
        let Command::History { read, .. } = &commands[0] else {
            panic!("read")
        };
        app.bind(9, pane, read);
        let range = engine.history().range();
        let state = History {
            ticket: read.ticket,
            scope: Scope {
                host: [1; 16],
                pane,
                epoch: engine.epoch(),
            },
            start: range.start,
            next: range.next,
            top: range.next - 24,
            column: 0,
            bytes: range.bytes,
            evicted: range.evicted,
            screen: Screen::from(&engine.snapshot().view(24).unwrap()),
        };
        let message = Message::History { request: 9, state };
        let paged = encode(&message, FRAME).unwrap().len();
        assert!(paged < baseline + 1024);
        app.accept(message).unwrap();
        let frame = String::from_utf8(app.draw().unwrap()).unwrap();
        assert!(frame.contains("History"));
        assert!(!frame.contains("History ↑"));
        assert!(!frame.contains("Copy "));
        let begin = Instant::now();
        let mut drawn = 0;
        for _ in 0..100 {
            drawn = std::hint::black_box(app.draw().unwrap()).len();
        }
        eprintln!(
            "width={width} rows={} live_bytes={baseline} page_bytes={paged} draw_bytes={drawn} draw100_ms={}",
            engine.history().count(),
            begin.elapsed().as_millis()
        );
        assert!(drawn < usize::from(width) * 24 * 32);
    }
}

#[test]
fn offset() {
    let extent = Extent::new(80, 12).unwrap();
    let mut world = World::default();
    let created = world.create(Geometry::new(80, 12).unwrap()).unwrap();
    let pane = created.pane;
    let mut app = App::new(Id::new(100).unwrap(), created.session, extent);
    app.catalog(world.snapshot()).unwrap();
    app.decorate(Decor {
        header: Header::format(Some("scroll={{pane.scroll}};")).unwrap(),
        status: Status::format(
            Some(vec![
                Line::new("", "", "").unwrap(),
                Line::new("scroll={{pane.scroll}};notice={{notice.text}};", "", "").unwrap(),
            ]),
            "UTC",
            15,
        )
        .unwrap(),
    });
    app.tick(Instant::now() + Duration::from_secs(3), UNIX_EPOCH);
    let mut engine = Engine::new(extent, 50).unwrap();
    for index in 0..70 {
        engine
            .feed(format!("line-{index:02}\r\n").as_bytes())
            .unwrap();
    }
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();

    let commands = app.handle(Gesture::History(-1)).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("history read expected");
    };
    app.bind(1, pane, read);
    let range = engine.history().range();
    let scope = Scope {
        host: [2; 16],
        pane,
        epoch: engine.epoch(),
    };
    app.accept(Message::History {
        request: 1,
        state: History {
            ticket: read.ticket,
            scope,
            start: range.start,
            next: range.next,
            top: range.next - 10,
            column: 0,
            bytes: range.bytes,
            evicted: range.evicted,
            screen: Screen::from(&engine.snapshot().view(10).unwrap()),
        },
    })
    .unwrap();
    let frame = String::from_utf8(app.draw().unwrap()).unwrap();
    assert!(frame.contains("History 10/50"));
    assert!(!frame.contains("History 10/50 +"));
    assert!(frame.contains("scroll=10/50;notice=;"));

    let commands = app.handle(Gesture::Pan(Key::Right)).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("horizontal history read expected");
    };
    assert_eq!(read.column, 4);
    app.bind(2, pane, read);
    app.accept(Message::History {
        request: 2,
        state: History {
            ticket: read.ticket,
            scope,
            start: range.start,
            next: range.next,
            top: range.next - 10,
            column: 4,
            bytes: range.bytes,
            evicted: range.evicted,
            screen: Screen::from(&engine.snapshot().view(10).unwrap()),
        },
    })
    .unwrap();
    let frame = String::from_utf8(app.draw().unwrap()).unwrap();
    assert!(frame.contains("History 10/50 +4"));
    assert!(frame.contains("scroll=10/50 +4;notice=;"));

    assert!(
        app.handle(Gesture::Input(Input::Key(Key::End)))
            .unwrap()
            .is_empty()
    );
    let frame = String::from_utf8(app.draw().unwrap()).unwrap();
    assert!(!frame.contains("History "));
    assert!(!frame.contains("Live"));
    assert!(frame.contains("scroll=;notice=;"));
}
