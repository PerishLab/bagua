use super::*;
use protocol::wire::{Message, Patch, Screen, Span};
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

fn glyph(cell: &terminal::Cell) -> &str {
    if cell.text.is_empty() && cell.width == 1 {
        " "
    } else {
        cell.text.view()
    }
}

fn anchor<'a>(screen: &'a Screen, cell: &terminal::Cell) -> Option<&'a str> {
    cell.link
        .and_then(|slot| screen.links.get(usize::from(slot.get() - 1)))
        .map(String::as_str)
}

#[test]
fn cached() {
    let mut app = app();
    let pane = app.focus().unwrap();
    let mut engine = terminal::Engine::new(Extent::new(80, 24).unwrap(), 0).unwrap();
    engine.feed(b"row0\r\nrow1\r\n\xe4\xb8\xad").unwrap();
    let initial = Screen::from(&engine.snapshot());
    app.accept(Message::Screen {
        pane,
        state: initial.clone(),
    })
    .unwrap();
    let before = app.paint().unwrap();
    let inset = usize::from(app.decor.status.inset());

    let cell = terminal::Cell {
        text: terminal::Text::from('X'),
        ..Default::default()
    };
    let next = initial.revision.next().unwrap();
    let patch = Patch {
        bytes: initial.bytes + 1,
        unsupported: initial.unsupported,
        bells: initial.bells,
        base: initial.revision,
        revision: next,
        extent: initial.extent,
        cursor: initial.cursor,
        modes: initial.modes,
        wrapped: initial.wrapped.clone(),
        rows: vec![Span {
            row: 1,
            start: 0,
            cells: vec![cell],
        }],
    };
    app.accept(Message::Patch { pane, state: patch }).unwrap();
    let after = app.paint().unwrap();
    assert!(Arc::ptr_eq(&before.rows[inset], &after.rows[inset]));
    assert!(!Arc::ptr_eq(
        &before.rows[inset + 1],
        &after.rows[inset + 1]
    ));
    assert!(Arc::ptr_eq(&before.rows[inset + 2], &after.rows[inset + 2]));

    let bad = Patch {
        bytes: initial.bytes + 2,
        unsupported: initial.unsupported,
        bells: initial.bells,
        base: next,
        revision: next.next().unwrap(),
        extent: initial.extent,
        cursor: initial.cursor,
        modes: initial.modes,
        wrapped: initial.wrapped.clone(),
        rows: vec![Span {
            row: 2,
            start: 1,
            cells: vec![cell],
        }],
    };
    assert!(app.accept(Message::Patch { pane, state: bad }).is_err());
    assert_eq!(app.screen(pane).unwrap().revision, next);
    assert_eq!(
        app.screen(pane).unwrap().cells[2 * 80].text.view(),
        "\u{4e2d}"
    );
}

#[test]
fn compact() {
    let mut app = app();
    let pane = app.focus().unwrap();
    let mut engine = terminal::Engine::new(Extent::new(80, 24).unwrap(), 0).unwrap();
    engine
        .feed(
            b"\x1b[1;3;38;2;12;34;56;48;5;236mAB\x1b[22;2;4;39mCD\x1b[7;49mEF\x1b[0m \x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\ \xe4\xb8\xad",
        )
        .unwrap();
    let source = Screen::from(&engine.snapshot());
    app.accept(Message::Screen {
        pane,
        state: source.clone(),
    })
    .unwrap();
    let paint = app.paint().unwrap();
    let inset = usize::from(app.decor.status.inset());
    assert!(paint.rows[inset].ends_with("\x1b[K"));
    assert!(!paint.rows[inset].contains("\x1b[0m\x1b["));

    let mut drawn = terminal::Engine::new(paint.extent, 0).unwrap();
    drawn.feed(b"\x1b[?7l").unwrap();
    drawn.feed(&paint.render(None)).unwrap();
    let rendered = Screen::from(&drawn.snapshot());
    for x in 0..80 {
        let want = &source.cells[x];
        let got = &rendered.cells[inset * 80 + x];
        assert_eq!(got.width, want.width, "col {x}");
        assert_eq!(got.style, want.style, "col {x}");
        assert_eq!(glyph(got), glyph(want), "col {x}");
        assert_eq!(anchor(&rendered, got), anchor(&source, want), "col {x}");
    }
}
