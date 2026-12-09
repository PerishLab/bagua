use client::{App, Decor, Gesture, Header, Status};
use protocol::{
    Command,
    wire::{
        History, Message, Scope, Screen,
        mount::{Binding, Origin, Scope as Bound, Source, Summary},
    },
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant, UNIX_EPOCH},
};
use terminal::{Engine, Extent, Point};
use workspace::{Edge, Geometry, Id, Operation, State, World};

fn setup() -> (App, Engine) {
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
    let mut status = Status::format(None, "Asia/Shanghai", 15).unwrap();
    status.edge = Edge::Top;
    app.decorate(Decor {
        header: Header::format(None).unwrap(),
        status,
    });
    app.tick(Instant::now() + Duration::from_secs(3), UNIX_EPOCH);
    let mut engine = Engine::new(Extent::new(100, 7).unwrap(), 50).unwrap();
    for index in 0..70 {
        engine
            .feed(format!("line-{index:02}\r\n").as_bytes())
            .unwrap();
    }
    app.accept(Message::Screen {
        pane: created.pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();
    app.instance(Some([9; 16]));
    let mut additional = BTreeMap::new();
    additional.insert(
        "extra".into(),
        Summary {
            summary: "ok".into(),
            confirmed: Some(3661),
            error: None,
        },
    );
    app.accept(Message::Binding(Binding {
        front: None,
        scope: Bound {
            instance: [9; 16],
            pane: created.pane,
            generation: 1,
        },
        source: Some(Source {
            provider: "files".into(),
            origin: Origin {
                runtime: "codex".into(),
                namespace: "default".into(),
                session: "sess-1".into(),
            },
        }),
        state: Summary {
            summary: "ready".into(),
            confirmed: Some(3661),
            error: None,
        },
        additional,
    }))
    .unwrap();
    (app, engine)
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

fn click(column: u16, row: u16) -> crossterm::event::MouseEvent {
    crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    }
}

#[test]
fn providers() {
    let (mut app, engine) = setup();
    browse(&mut app, &engine, 41, 10);
    let mut screen = Engine::new(Extent::new(100, 20).unwrap(), 0).unwrap();
    for chunk in app.draw().unwrap().chunks(terminal::CHUNK) {
        screen.feed(chunk).unwrap();
    }
    let snapshot = screen.snapshot();
    let header: String = (0..100)
        .map(|x| String::from(snapshot.cell(Point { x, y: 9 }).unwrap().text))
        .collect();
    assert!(header.starts_with("files "));
    assert!(header.ends_with(" History 10/50 "));
    let column = 42u16;
    assert_eq!(snapshot.cell(Point { x: column, y: 9 }).unwrap().text, "e");

    assert!(app.mouse(click(85, 9)).unwrap().is_empty());
    assert!(app.reading().is_none());

    assert!(app.mouse(click(column, 9)).unwrap().is_empty());
    assert_eq!(app.domain(), Some("extra"));

    let (mut other, engine) = setup();
    browse(&mut other, &engine, 42, 10);
    assert!(other.mouse(click(0, 9)).unwrap().is_empty());
    assert_eq!(other.domain(), Some("files"));
}
