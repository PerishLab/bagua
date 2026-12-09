use client::{App, Decor, Gesture, Header, Status};
use protocol::{
    Command, Failure, Reply,
    wire::{
        Foreground, History, Message, Scope, Screen,
        mount::{Binding, Front, Scope as Bound, Summary},
    },
};
use std::collections::BTreeMap;
use std::time::{Duration, Instant, UNIX_EPOCH};
use terminal::{Engine, Extent, Point};
use workspace::{Edge, Geometry, Id, Operation, State, World};

fn setup() -> (App, World) {
    let geometry = Geometry::new(100, 8).unwrap();
    let actor = Id::new(100).unwrap();
    let mut world = World::default();
    let created = world.create(geometry).unwrap();
    world
        .apply(
            actor,
            Operation::Join {
                session: created.session,
                viewport: geometry,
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
    world.observe(created.pane, State::Running).unwrap();
    let mut app = App::new(actor, created.session, Extent::new(100, 8).unwrap());
    app.catalog(world.snapshot()).unwrap();
    let mut engine = Engine::new(Extent::new(100, 7).unwrap(), 0).unwrap();
    engine.feed(b"content\x1b[?1000h").unwrap();
    app.accept(Message::Screen {
        pane: created.pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();
    let mut status = Status::format(None, "Asia/Shanghai", 15).unwrap();
    status.edge = Edge::Top;
    app.decorate(Decor {
        header: Header::format(None).unwrap(),
        status,
    });
    let now = Instant::now() + Duration::from_secs(3);
    app.tick(now, UNIX_EPOCH + Duration::from_secs(16 * 3600));
    app.context(
        created.pane,
        Some(Foreground {
            pid: 10,
            session: 10,
            started: 1,
            command: "codex".into(),
            cwd: "/safe/project".into(),
        }),
        now,
    )
    .unwrap();
    (app, world)
}

fn picture(app: &App) -> terminal::Snapshot {
    let mut engine = Engine::new(Extent::new(100, 20).unwrap(), 0).unwrap();
    for chunk in app.draw().unwrap().chunks(terminal::CHUNK) {
        engine.feed(chunk).unwrap();
    }
    engine.snapshot()
}

fn line(screen: &terminal::Snapshot, y: u16, width: u16) -> String {
    (0..width)
        .map(|x| String::from(screen.cell(Point { x, y }).unwrap().text))
        .collect()
}

fn browse(app: &mut App, engine: &Engine, request: u64, back: u64) {
    let pane = app.focus().unwrap();
    let commands = app.handle(Gesture::History(-1)).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("history read expected");
    };
    app.bind(request, pane, read);
    let range = engine.history().range();
    app.accept(Message::History {
        request,
        state: History {
            ticket: read.ticket,
            scope: Scope {
                host: [3; 16],
                pane,
                epoch: engine.epoch(),
            },
            start: range.start,
            next: range.next,
            top: range.next - back,
            column: 0,
            bytes: range.bytes,
            evicted: range.evicted,
            screen: Screen::from(&engine.snapshot().view(back as usize).unwrap()),
        },
    })
    .unwrap();
}

#[test]
fn headed() {
    let (mut app, mut world) = setup();
    let first = Id::new(3).unwrap();
    world
        .apply(app.actor(), Operation::Window(app.target()))
        .unwrap();
    app.catalog(world.snapshot()).unwrap();
    let second = app.focus().unwrap();
    let mut status = Status::format(None, "Asia/Shanghai", 15).unwrap();
    status.edge = Edge::Bottom;
    app.decorate(Decor {
        header: Header::format(None).unwrap(),
        status,
    });
    let mut engine = Engine::new(Extent::new(100, 7).unwrap(), 50).unwrap();
    for index in 0..70 {
        engine
            .feed(format!("line-{index:02}\r\n").as_bytes())
            .unwrap();
    }
    app.accept(Message::Screen {
        pane: second,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();

    browse(&mut app, &engine, 11, 10);
    let screen = picture(&app);
    assert!(line(&screen, 7, 100).contains(" History 10/50 "));
    assert!(!line(&screen, 8, 100).contains("History"));
    let click = crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: 15,
        row: 9,
        modifiers: crossterm::event::KeyModifiers::NONE,
    };
    assert_eq!(
        app.mouse(click).unwrap(),
        vec![Command::Workspace(Operation::Focus(first))]
    );

    let narrow = Extent::new(40, 8).unwrap();
    world
        .apply(
            app.actor(),
            Operation::Resize {
                session: app.target(),
                geometry: Geometry::new(40, 8).unwrap(),
            },
        )
        .unwrap();
    app.catalog(world.snapshot()).unwrap();
    app.resize(narrow);
    engine.resize(Extent::new(40, 7).unwrap()).unwrap();
    app.accept(Message::Screen {
        pane: second,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();
    assert!(app.handle(Gesture::Live).unwrap().is_empty());
    browse(&mut app, &engine, 12, 10);
    let screen = picture(&app);
    assert!(line(&screen, 7, 40).ends_with(" History 10/50 "));

    assert!(app.handle(Gesture::Select).unwrap().is_empty());
    let screen = picture(&app);
    let copied = line(&screen, 7, 40);
    assert!(copied.contains(" Copy "));
    assert!(copied.ends_with(' '));
    assert!(!line(&screen, 8, 40).contains("Copy"));

    world
        .apply(
            app.actor(),
            Operation::Decorate {
                session: app.target(),
                enabled: false,
                edge: Edge::Bottom,
            },
        )
        .unwrap();
    app.catalog(world.snapshot()).unwrap();
    engine.resize(Extent::new(40, 8).unwrap()).unwrap();
    app.accept(Message::Screen {
        pane: second,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();
    assert!(app.handle(Gesture::Live).unwrap().is_empty());
    app.tick(Instant::now() + Duration::from_secs(10), UNIX_EPOCH);
    browse(&mut app, &engine, 13, 10);
    let screen = picture(&app);
    assert!(line(&screen, 8, 40).contains(" History 10/50 "));
    assert!(screen.cell(Point { x: 1, y: 8 }).unwrap().style.bold());
}

#[test]
fn alerts() {
    let (mut app, _) = setup();
    let pane = app.focus().unwrap();
    let commands = app.handle(Gesture::History(-1)).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("history read expected");
    };
    app.bind(21, pane, read);
    app.accept(Message::Reply(Reply {
        request: 21,
        result: Err(Failure::Baseline),
    }))
    .unwrap();
    let screen = picture(&app);
    assert!(line(&screen, 0, 100).contains("No scrollback retained in this pane"));
    assert!(screen.cell(Point { x: 1, y: 0 }).unwrap().style.bold());

    app.status("saved");
    let screen = picture(&app);
    assert!(line(&screen, 0, 100).contains(" saved "));
    assert!(!screen.cell(Point { x: 1, y: 0 }).unwrap().style.bold());

    let mut engine = Engine::new(Extent::new(100, 7).unwrap(), 50).unwrap();
    for _ in 0..60 {
        engine.feed(b"line\r\n").unwrap();
    }
    browse(&mut app, &engine, 22, 5);
    let commands = app.handle(Gesture::History(-1)).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("scoped history read expected");
    };
    app.bind(23, pane, read);
    app.accept(Message::Finished {
        request: 23,
        result: Err(Failure::Baseline.into()),
    })
    .unwrap();
    let screen = picture(&app);
    assert!(line(&screen, 0, 100).contains("History expired. Scroll up to reopen"));
    assert!(screen.cell(Point { x: 1, y: 0 }).unwrap().style.bold());
}

#[test]
fn mounted() {
    let (mut app, _) = setup();
    let pane = app.focus().unwrap();
    let mut engine = Engine::new(Extent::new(100, 7).unwrap(), 50).unwrap();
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
    app.instance(Some([9; 16]));
    app.accept(Message::Binding(Binding {
        front: Some(Front::Confirmed(3661)),
        scope: Bound {
            instance: [9; 16],
            pane,
            generation: 1,
        },
        source: None,
        state: Summary::default(),
        additional: BTreeMap::new(),
    }))
    .unwrap();
    let screen = picture(&app);
    assert!(line(&screen, 9, 100).contains("Last seen 01:01:01Z"));
    browse(&mut app, &engine, 31, 10);
    let screen = picture(&app);
    let header = line(&screen, 9, 100);
    assert!(header.contains("Last seen 01:01:01Z"));
    assert!(header.ends_with(" History 10/50 "));
    assert!(!line(&screen, 0, 100).contains("History"));
    assert!(app.handle(Gesture::Select).unwrap().is_empty());
    let screen = picture(&app);
    let header = line(&screen, 9, 100);
    assert!(header.contains("Last seen 01:01:01Z"));
    assert!(header.contains(" Copy "));
    assert!(!line(&screen, 0, 100).contains("Copy"));
}
