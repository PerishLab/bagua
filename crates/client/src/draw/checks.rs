use super::*;
use protocol::wire::{Message, Screen};
use std::time::{Duration, Instant, UNIX_EPOCH};
use workspace::{Geometry, Id, World};

fn app() -> App {
    let mut world = World::default();
    let created = world.create(Geometry::new(80, 24).unwrap()).unwrap();
    let mut app = App::new(
        Id::new(100).unwrap(),
        created.session,
        Extent::new(80, 24).unwrap(),
    );
    app.catalog(world.snapshot()).unwrap();
    app
}

#[test]
fn minutes() {
    let mut app = app();
    let now = Instant::now();
    let wall = UNIX_EPOCH + Duration::from_secs(23 * 3600 + 59 * 60);
    app.tick(now, wall);
    let notice = app.paint().unwrap();
    app.tick(now + Duration::from_secs(2), wall + Duration::from_secs(2));
    let first = app.paint().unwrap();
    let expired = first.render(Some(&notice));
    assert_eq!(
        expired.windows(3).filter(|bytes| *bytes == b";1H").count(),
        1
    );
    assert!(!expired.windows(4).any(|bytes| bytes == b"\x1b[2J"));
    app.tick(
        now + Duration::from_secs(15),
        wall + Duration::from_secs(15),
    );
    assert!(app.paint().unwrap().render(Some(&first)).is_empty());
    app.tick(
        now + Duration::from_secs(60),
        wall + Duration::from_secs(60),
    );
    let bytes = app.paint().unwrap().render(Some(&first));
    assert_eq!(bytes.windows(3).filter(|bytes| *bytes == b";1H").count(), 1);
    assert!(bytes.windows(5).any(|bytes| bytes == b"00:00"));
    assert!(bytes.starts_with(b"\x1b[?2026h"));
    assert!(bytes.ends_with(b"\x1b[?2026l"));
    assert!(bytes.len() < 200);
}

#[test]
fn cursor() {
    let mut before = app().paint().unwrap();
    before.cursor = Some(Point { x: 1, y: 1 });
    let mut after = before.clone();
    after.rows[0] = format!("{}x", after.rows[0]).into();
    after.cursor = Some(Point { x: 2, y: 2 });
    let frame = String::from_utf8(after.render(Some(&before))).unwrap();
    assert!(frame.contains("\x1b[3;3H"));
    assert!(!frame.contains("\x1b[?25"));
    assert!(!frame.contains("\x1b[?12"));

    after.extent = Extent::new(80, 23).unwrap();
    let frame = String::from_utf8(after.render(Some(&before))).unwrap();
    assert!(!frame.contains("\x1b[?25"));

    let mut hidden = after.clone();
    hidden.cursor = None;
    let frame = String::from_utf8(hidden.render(Some(&after))).unwrap();
    assert_eq!(frame.matches("\x1b[?25l").count(), 1);
    assert!(!frame.contains("\x1b[?25h"));

    let mut updated = hidden.clone();
    updated.rows[1] = format!("{}y", updated.rows[1]).into();
    let frame = String::from_utf8(updated.render(Some(&hidden))).unwrap();
    assert!(!frame.contains("\x1b[?25"));

    let frame = String::from_utf8(after.render(Some(&hidden))).unwrap();
    assert!(frame.ends_with("\x1b[3;3H\x1b[?25h\x1b[?2026l"));
    assert!(!frame.contains("\x1b[?25l"));
}

#[test]
fn visibility() {
    let mut app = app();
    let pane = app.focus().unwrap();
    let mut engine = terminal::Engine::new(Extent::new(80, 24).unwrap(), 0).unwrap();
    for (bytes, visible) in [(b"a\x1b[?25l\r\nb".as_slice(), false), (b"\x1b[?25h", true)] {
        engine.feed(bytes).unwrap();
        app.accept(Message::Screen {
            pane,
            state: Screen::from(&engine.snapshot()),
        })
        .unwrap();
        assert_eq!(app.paint().unwrap().cursor.is_some(), visible);
    }

    app.select(pane, Point::default(), false).unwrap();
    assert!(app.paint().unwrap().cursor.is_none());
    app.live();
    assert!(app.paint().unwrap().cursor.is_some());

    let commands = app.scroll(pane, -1).unwrap();
    let [protocol::Command::History { read, .. }] = commands.as_slice() else {
        panic!("expected a history read");
    };
    app.bind(1, pane, read);
    let mut screen = Screen::from(&engine.snapshot());
    screen.cursor.visible = false;
    app.accept(Message::History {
        request: 1,
        state: protocol::wire::History {
            ticket: read.ticket,
            scope: protocol::wire::Scope {
                host: [1; 16],
                pane,
                epoch: 0,
            },
            start: 0,
            next: 1,
            top: 0,
            column: 0,
            bytes: 0,
            evicted: 0,
            screen,
        },
    })
    .unwrap();
    assert!(app.history(pane).is_some());
    assert!(app.paint().unwrap().cursor.is_none());
    app.live();
    assert!(app.paint().unwrap().cursor.is_some());
}

#[test]
fn pressure() {
    let mut app = app();
    let mut engine = terminal::Engine::new(Extent::new(80, 24).unwrap(), 0).unwrap();
    let mut previous = app.paint().unwrap();
    let mut bytes = 0;
    for index in 0..1000 {
        engine.feed(format!("\r{index:04}").as_bytes()).unwrap();
        app.accept(Message::Screen {
            pane: Id::new(3).unwrap(),
            state: Screen::from(&engine.snapshot()),
        })
        .unwrap();
        let next = app.paint().unwrap();
        let frame = next.render(Some(&previous));
        assert_eq!(frame.windows(3).filter(|bytes| *bytes == b";1H").count(), 1);
        assert!(frame.len() < 200);
        bytes += frame.len();
        previous = next;
    }
    assert!(bytes < 200_000);
    assert!(app.paint().unwrap().render(Some(&previous)).is_empty());
    app.resize(Extent::new(2, 1).unwrap());
    let next = app.paint().unwrap();
    let resized = next.render(Some(&previous));
    assert!(resized.windows(6).any(|bytes| bytes == b"\x1b[2;1H"));
    assert!(!resized.windows(3).any(|bytes| bytes == b"\x1b[J"));
    assert!(
        !resized
            .windows(4)
            .any(|bytes| matches!(bytes, b"\x1b[2J" | b"\x1b[2K"))
    );
    let mut screen = terminal::Engine::new(next.extent, 0).unwrap();
    screen.feed(b"\x1b[?7lXX\r\nXX").unwrap();
    screen.feed(&resized).unwrap();
    let mut fresh = terminal::Engine::new(next.extent, 0).unwrap();
    fresh.feed(b"\x1b[?7l").unwrap();
    fresh.feed(&next.render(None)).unwrap();
    assert_eq!(screen.snapshot().contents(), fresh.snapshot().contents());
}

#[test]
fn footer() {
    let actor = Id::new(100).unwrap();
    let mut world = World::default();
    world
        .apply(
            actor,
            workspace::Operation::Enter(workspace::Entry {
                name: "workspace".into(),
                viewport: Geometry::new(56, 46).unwrap(),
                create: true,
                observe: false,
                fixed: false,
            }),
        )
        .unwrap();
    let mut app = App::new(actor, Id::new(1).unwrap(), Extent::new(56, 46).unwrap());
    app.catalog(world.snapshot()).unwrap();

    let mut engine = terminal::Engine::new(Extent::new(56, 46).unwrap(), 0).unwrap();
    engine
        .feed(b"\x1b[44;1Hinput\x1b[45;1Hrule\x1b[46;1Hstatus\x1b[44;6H")
        .unwrap();
    app.accept(Message::Screen {
        pane: Id::new(3).unwrap(),
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();

    app.resize(Extent::new(56, 27).unwrap());
    assert!(app.projecting());
    assert!(app.deferring());
    let projected = app.paint().unwrap();
    let inset = app.decor.status.inset();
    assert_eq!(
        projected.cursor,
        Some(Point {
            x: 5,
            y: 24 + inset
        })
    );
    let mut drawn = terminal::Engine::new(projected.extent, 0).unwrap();
    drawn.feed(b"\x1b[?7l").unwrap();
    drawn.feed(&projected.render(None)).unwrap();
    let view = drawn.snapshot();
    assert_eq!(
        view.cell(Point {
            x: 0,
            y: 24 + inset
        })
        .unwrap()
        .text,
        "i"
    );
    assert_eq!(
        view.cell(Point {
            x: 0,
            y: 25 + inset
        })
        .unwrap()
        .text,
        "r"
    );
    assert_eq!(
        view.cell(Point {
            x: 0,
            y: 26 + inset
        })
        .unwrap()
        .text,
        "s"
    );

    app.resize(Extent::new(56, 1 + inset).unwrap());
    let single = app.paint().unwrap();
    assert_eq!(single.cursor, Some(Point { x: 5, y: inset }));
}
