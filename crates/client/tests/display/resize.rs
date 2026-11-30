use super::{picture, setup};
use client::App;
use protocol::wire::{Message, Screen};
use terminal::{Engine, Extent, Point};
use workspace::{Geometry, Operation, World};

fn viewport(app: &mut App, world: &mut World, columns: u16, rows: u16) {
    app.resize(Extent::new(columns, rows).unwrap());
    world
        .apply(
            app.actor(),
            Operation::Resize {
                session: app.target(),
                geometry: Geometry::new(columns, rows).unwrap(),
            },
        )
        .unwrap();
    app.catalog(world.snapshot()).unwrap();
}

#[test]
fn preview() {
    let (mut app, mut world) = setup();
    let pane = app.focus().unwrap();
    let mut engine = Engine::new(Extent::new(100, 7).unwrap(), 0).unwrap();
    engine.feed(b"\r").unwrap();
    engine.feed("visible-123中".as_bytes()).unwrap();
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();

    viewport(&mut app, &mut world, 12, 5);
    app.resize(Extent::new(100, 8).unwrap());
    assert!(app.screen(pane).is_none());
    assert_eq!(app.missing(), vec![pane]);
    let preview = picture(&app);
    assert!(preview.contents().contains("visible-123"));
    assert_ne!(preview.cell(Point { x: 11, y: 1 }).unwrap().text, "中");

    engine.resize(Extent::new(12, 4).unwrap()).unwrap();
    engine.feed(b"\x1b[H\x1b[2Jfresh").unwrap();
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();
    assert!(app.missing().is_empty());
    assert!(picture(&app).contents().contains("fresh"));
}

#[test]
fn roundtrip() {
    let (mut app, mut world) = setup();
    let pane = app.focus().unwrap();
    let old = app.screen(pane).unwrap().clone();

    viewport(&mut app, &mut world, 12, 5);
    viewport(&mut app, &mut world, 100, 8);
    app.accept(Message::Screen { pane, state: old }).unwrap();

    assert!(app.screen(pane).is_none());
    assert_eq!(app.missing(), vec![pane]);
    assert!(picture(&app).contents().contains("content"));
}

#[test]
fn anchor() {
    let (mut app, mut world) = setup();
    let pane = app.focus().unwrap();
    let mut engine = Engine::new(Extent::new(100, 7).unwrap(), 0).unwrap();
    engine.feed(b"\x1b[?25l").unwrap();
    engine.feed(b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7").unwrap();
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();

    app.resize(Extent::new(100, 5).unwrap());
    assert_eq!(picture(&app).cell(Point { x: 0, y: 1 }).unwrap().text, "4");
    assert_eq!(picture(&app).cell(Point { x: 0, y: 4 }).unwrap().text, "7");

    viewport(&mut app, &mut world, 100, 5);
    assert!(app.screen(pane).is_none());
    assert_eq!(picture(&app).cell(Point { x: 0, y: 1 }).unwrap().text, "4");
    assert_eq!(picture(&app).cell(Point { x: 0, y: 4 }).unwrap().text, "7");

    engine.resize(Extent::new(100, 4).unwrap()).unwrap();
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();
    assert_eq!(picture(&app).cell(Point { x: 0, y: 1 }).unwrap().text, "4");
    assert_eq!(picture(&app).cell(Point { x: 0, y: 4 }).unwrap().text, "7");
}

#[test]
fn caret() {
    let (mut app, mut world) = setup();
    let pane = app.focus().unwrap();
    let mut engine = Engine::new(Extent::new(100, 7).unwrap(), 0).unwrap();
    engine.feed(b"content").unwrap();
    engine.feed(b"\x1b[7;2H").unwrap();
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();

    app.resize(Extent::new(100, 5).unwrap());
    let cursor = picture(&app).cursor();
    assert!(cursor.visible);
    assert_eq!(cursor.position, Point { x: 1, y: 4 });
    viewport(&mut app, &mut world, 100, 5);
    assert!(app.screen(pane).is_none());
    assert_eq!(picture(&app).cursor(), cursor);
}
