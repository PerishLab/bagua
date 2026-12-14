use terminal::{Cell, Color, Engine, Extent, Point};

fn engine() -> Engine {
    Engine::new(Extent::new(8, 3).unwrap(), 8).unwrap()
}

#[test]
fn fragments() {
    let bytes = "e\u{301}中\x1b[31mX\x1b[0m\r\nY\x1b[?1h".as_bytes();
    let mut reference = engine();
    reference.feed(bytes).unwrap();
    let expected = reference.snapshot();
    for boundary in 0..=bytes.len() {
        let mut actual = engine();
        actual.feed(&bytes[..boundary]).unwrap();
        actual.feed(&bytes[boundary..]).unwrap();
        let actual = actual.snapshot();
        assert_eq!(actual.contents(), expected.contents());
        assert_eq!(actual.cursor(), expected.cursor());
        assert_eq!(actual.modes(), expected.modes());
        for x in 0..8 {
            assert_eq!(
                actual.cell(Point { x, y: 0 }),
                expected.cell(Point { x, y: 0 })
            );
        }
    }
    assert_eq!(expected.cell(Point::default()).unwrap().text, "e\u{301}");
    assert_eq!(expected.cell(Point { x: 1, y: 0 }).unwrap().width, 2);
    assert_eq!(expected.cell(Point { x: 2, y: 0 }).unwrap().width, 0);
}

#[test]
fn editing() {
    let mut terminal = engine();
    terminal.feed(b"abcdef\rXY\x1b[K").unwrap();
    assert_eq!(terminal.snapshot().contents(), "XY");
    terminal
        .feed(b"\x1b[2;3H\x1b[1;38;2;1;2;3;48;5;9mZ")
        .unwrap();
    let snapshot = terminal.snapshot();
    let cell = snapshot.cell(Point { x: 2, y: 1 }).unwrap();
    assert_eq!(cell.text, "Z");
    assert_eq!(cell.style.foreground(), Color::Rgb(1, 2, 3));
    assert_eq!(cell.style.background(), Color::Indexed(9));
    assert!(cell.style.bold());
    assert_eq!(snapshot.cursor().position, Point { x: 3, y: 1 });
    terminal.feed(b"\x1b7\x1b[1;1Hq\x1b8!").unwrap();
    assert_eq!(
        terminal.snapshot().cell(Point { x: 3, y: 1 }).unwrap().text,
        "!"
    );
}

#[test]
fn insertion() {
    let mut terminal = engine();
    terminal.feed(b"abcd\r\x1b[2C\x1b[@").unwrap();
    assert_eq!(terminal.snapshot().contents(), "ab cd");
    terminal.feed(b"\x1b[P").unwrap();
    assert_eq!(terminal.snapshot().contents(), "abcd");
    terminal.feed(b"\x1b[2X").unwrap();
    assert_eq!(terminal.snapshot().contents(), "ab");
    terminal.feed(b"\x1b[2J").unwrap();
    assert_eq!(terminal.snapshot().contents(), "");
    assert_eq!(terminal.snapshot().cursor().position, Point { x: 2, y: 0 });
}

#[test]
fn region() {
    let mut terminal = Engine::new(Extent::new(4, 4).unwrap(), 4).unwrap();
    terminal.feed(b"AAAA\r\nBBBB\r\nCCCC\r\nDDDD").unwrap();
    terminal.feed(b"\x1b[2;3r\x1b[3;1H\n").unwrap();
    let snapshot = terminal.snapshot();
    assert_eq!(snapshot.cell(Point { x: 0, y: 0 }).unwrap().text, "A");
    assert_eq!(snapshot.cell(Point { x: 0, y: 1 }).unwrap().text, "C");
    assert_eq!(snapshot.cell(Point { x: 0, y: 2 }).unwrap().text, "");
    assert_eq!(snapshot.cell(Point { x: 0, y: 3 }).unwrap().text, "D");
    assert_eq!(snapshot.history(), 0);
}

#[test]
fn wide() {
    let mut terminal = Engine::new(Extent::new(4, 2).unwrap(), 0).unwrap();
    terminal.feed("abc中".as_bytes()).unwrap();
    let snapshot = terminal.snapshot();
    assert!(!snapshot.wrapped(0));
    assert_eq!(snapshot.contents(), "abc\n中");
    assert_eq!(snapshot.cell(Point { x: 0, y: 1 }).unwrap().width, 2);
    assert_eq!(snapshot.cell(Point { x: 1, y: 1 }).unwrap().width, 0);
    terminal.feed(b"\x1b[2;2Hx").unwrap();
    let snapshot = terminal.snapshot();
    assert_eq!(snapshot.cell(Point { x: 0, y: 1 }).unwrap().width, 1);
    assert_eq!(snapshot.cell(Point { x: 1, y: 1 }).unwrap().text, "x");
    assert!(snapshot.cell(Point { x: 4, y: 0 }).is_none());
}

#[test]
fn wrapping() {
    let mut terminal = Engine::new(Extent::new(4, 2).unwrap(), 0).unwrap();
    terminal.feed(b"abcde").unwrap();
    let snapshot = terminal.snapshot();
    assert!(snapshot.wrapped(0));
    assert_eq!(snapshot.contents(), "abcde");
    let report = terminal.feed(b"\x1b[?7l").unwrap();
    assert_eq!(report.unsupported, 1);
}

#[test]
fn alternate() {
    let mut terminal = engine();
    terminal.feed(b"primary\x1b[?1049hALT").unwrap();
    let alternate = terminal.snapshot();
    assert!(alternate.modes().alternate);
    assert_eq!(alternate.contents(), "ALT");
    terminal.feed(b"\x1b[?1049l").unwrap();
    assert!(!terminal.modes().alternate);
    assert_eq!(terminal.snapshot().contents(), "primary");
    assert_eq!(alternate.contents(), "ALT");
}

#[test]
fn synchronized() {
    let mut terminal = engine();
    assert!(!terminal.synchronized());
    let report = terminal.feed(b"\x1b[?2026hhello").unwrap();
    assert_eq!(report.unsupported, 0);
    assert!(terminal.synchronized());
    assert_eq!(terminal.snapshot().contents(), "hello");
    let report = terminal.feed(b"\x1b[?2026l").unwrap();
    assert_eq!(report.unsupported, 0);
    assert!(!terminal.synchronized());
    terminal.feed(b"\x1b[?2026h\x1bc").unwrap();
    assert!(!terminal.synchronized());
    terminal.feed(b"\x1b[?2026h").unwrap();
    for _ in 0..17 {
        terminal.feed(&[b'a'; 4096]).unwrap();
    }
    assert!(!terminal.synchronized());
}

#[test]
fn styles() {
    let mut terminal = engine();
    terminal.feed(b"\x1b[2;3;4;7mX\x1b[0mY\x1b[?25l").unwrap();
    let snapshot = terminal.snapshot();
    let styled = snapshot.cell(Point::default()).unwrap().style;
    assert!(styled.dim() && styled.italic() && styled.underline());
    assert!(styled.inverse());
    let plain = snapshot.cell(Point { x: 1, y: 0 }).unwrap().style;
    assert!(!plain.dim() && !plain.italic() && !plain.underline());
    assert!(!plain.inverse());
    assert!(!snapshot.cursor().visible);
}

#[test]
fn combining() {
    let bytes = "a\u{301}a\u{301}".as_bytes();
    for boundary in 0..=bytes.len() {
        let mut actual = engine();
        actual.feed(&bytes[..boundary]).unwrap();
        actual.feed(&bytes[boundary..]).unwrap();
        let snapshot = actual.snapshot();
        assert_eq!(snapshot.contents(), "a\u{301}a\u{301}", "{boundary}");
        assert_eq!(snapshot.cursor().position, Point { x: 2, y: 0 });
        for x in 0..2 {
            assert_eq!(snapshot.cell(Point { x, y: 0 }).unwrap().text, "a\u{301}");
        }
    }
}

#[test]
fn sustained() {
    let bytes = "a\u{301}".repeat(12800).into_bytes();
    let mut actual = Engine::new(Extent::new(256, 64).unwrap(), 0).unwrap();
    for piece in bytes.chunks(4096) {
        actual.feed(piece).unwrap();
    }
    let snapshot = actual.snapshot();
    assert_eq!(snapshot.contents().as_bytes(), bytes);
    for y in 0..50 {
        for x in 0..256 {
            assert_eq!(snapshot.cell(Point { x, y }).unwrap().text, "a\u{301}");
        }
    }
}

#[test]
fn layout() {
    assert_eq!(std::mem::size_of::<Cell>(), 32);
    assert_eq!(std::mem::align_of::<Cell>(), 1);

    let mut terminal = Engine::new(Extent::new(8, 2).unwrap(), 8).unwrap();
    terminal.settle();
    assert_eq!(terminal.dirty(0), None);
    terminal
        .feed("\x1b[1;31m中\x1b[0mAB\r\nnext".as_bytes())
        .unwrap();
    assert_eq!(terminal.dirty(0), Some((0, 4)));
    assert_eq!(terminal.dirty(1), Some((0, 4)));

    terminal.settle();
    assert_eq!(terminal.dirty(0), None);
    terminal.feed(b"\r\nthird").unwrap();
    let view = terminal.snapshot().window(1, 1).unwrap();
    assert_eq!(view.cell(Point { x: 0, y: 0 }).unwrap().text, "");
    assert_eq!(view.cell(Point { x: 0, y: 0 }).unwrap().width, 1);
    assert_eq!(view.cell(Point { x: 1, y: 0 }).unwrap().text, "A");
    assert!(view.contents().starts_with(" AB"));
    assert_eq!(
        terminal
            .snapshot()
            .view(1)
            .unwrap()
            .cell(Point::default())
            .unwrap()
            .style
            .foreground(),
        Color::Indexed(1)
    );
}

#[test]
fn edges() {
    use std::collections::HashSet;
    let mut set = HashSet::new();
    set.insert(Cell::new());
    assert_eq!(set.len(), 1);
    assert_eq!(terminal::Text::ascii(0xff), terminal::Text::new());

    let mut screen = Engine::new(Extent::new(6, 2).unwrap(), 4).unwrap();
    screen.feed(b"PRI").unwrap();
    screen.settle();
    screen.feed(b"\x1b[?1049hALT").unwrap();
    screen.settle();
    screen.feed(b"\x1b[?1049l").unwrap();
    assert_eq!(screen.dirty(0), Some((0, 6)));
    screen.settle();
    screen.feed(b"\x1b[?47h").unwrap();
    assert_eq!(screen.dirty(0), Some((0, 6)));

    let mut wide = Engine::new(Extent::new(6, 2).unwrap(), 4).unwrap();
    wide.feed("中AB".as_bytes()).unwrap();
    wide.settle();
    wide.feed(b"\x1b[1;2H\x1b[K").unwrap();
    assert_eq!(wide.dirty(0), Some((0, 6)));
    wide.feed("\r中AB".as_bytes()).unwrap();
    wide.settle();
    wide.feed(b"\x1b[1;1H\x1b[1K").unwrap();
    assert_eq!(wide.dirty(0), Some((0, 2)));
    wide.feed("\r中AB".as_bytes()).unwrap();
    wide.settle();
    wide.feed(b"\x1b[1;2H\x1b[1X").unwrap();
    assert_eq!(wide.dirty(0), Some((0, 2)));
    wide.feed("\r中AB".as_bytes()).unwrap();
    wide.settle();
    wide.feed(b"\x1b[1;2H\x1b[P").unwrap();
    assert_eq!(wide.dirty(0), Some((0, 6)));

    let mut single = Engine::new(Extent::new(4, 1).unwrap(), 4).unwrap();
    single.feed("abc\u{2764}\u{fe0f}".as_bytes()).unwrap();
    let live = single.snapshot();
    assert_eq!(
        live.cell(Point { x: 0, y: 0 }).unwrap().text,
        "\u{2764}\u{fe0f}"
    );
    assert_eq!(live.cell(Point { x: 0, y: 0 }).unwrap().width, 2);
    assert_eq!(live.cursor().position, Point { x: 2, y: 0 });
    assert_eq!(live.view(1).unwrap().contents(), "abc");
}

#[test]
fn frame() {
    let mut engine = Engine::new(Extent::new(8, 2).unwrap(), 16).unwrap();
    engine.feed(b"one\r\ntwo\r\nthree\r\nfour").unwrap();
    let full = engine.snapshot();
    let live = engine.frame();
    assert!(full.history() >= 2);
    assert_eq!(live.history(), 0);
    assert_eq!(live.contents(), full.contents());
    assert_eq!(live.cursor(), full.cursor());
    assert_eq!(live.modes(), full.modes());
    assert_eq!(live.links(), full.links());
    assert_eq!(live.revision(), full.revision());
    assert_eq!(live.extent(), full.extent());
}
