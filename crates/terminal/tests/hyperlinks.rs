use std::num::NonZeroU8;
use terminal::{Engine, Extent, LINKS, Point, hyperlink};

#[test]
fn parsing() {
    assert!(hyperlink("http://example.com"));
    assert!(hyperlink(
        "https://accounts.google.com/o/oauth2/v2/auth?a=1&b=2"
    ));
    let stream = b"\x1b]8;id=auth;https://example.com/one\x07Click here\x1b]8;;\x07 plain \x1b]8;;http://example.org/two\x1b\\\xe7\x82\xb9\xe5\x87\xbb\x1b]8;;\x1b\\!";
    let mut full = Engine::new(Extent::new(40, 4).unwrap(), 4).unwrap();
    let report = full.feed(stream).unwrap();
    assert_eq!(report.unsupported, 0);
    let expected = full.snapshot();
    assert_eq!(
        expected.links(),
        vec![
            String::from("https://example.com/one"),
            String::from("http://example.org/two"),
        ]
    );
    for x in 0..10 {
        assert_eq!(
            expected.cell(Point { x, y: 0 }).unwrap().link,
            NonZeroU8::new(1)
        );
    }
    for x in 10..17 {
        assert_eq!(expected.cell(Point { x, y: 0 }).unwrap().link, None);
    }
    assert_eq!(
        expected.cell(Point { x: 17, y: 0 }).unwrap().link,
        NonZeroU8::new(2)
    );
    assert_eq!(
        expected.cell(Point { x: 18, y: 0 }).unwrap().link,
        NonZeroU8::new(2)
    );
    assert_eq!(expected.cell(Point { x: 21, y: 0 }).unwrap().link, None);
    for split in 0..=stream.len() {
        let mut chunked = Engine::new(Extent::new(40, 4).unwrap(), 4).unwrap();
        let first = chunked.feed(&stream[..split]).unwrap();
        let second = chunked.feed(&stream[split..]).unwrap();
        assert_eq!(first.unsupported + second.unsupported, 0);
        let actual = chunked.snapshot();
        assert_eq!(actual.links(), expected.links());
        for x in 0..24 {
            assert_eq!(
                actual.cell(Point { x, y: 0 }),
                expected.cell(Point { x, y: 0 })
            );
        }
    }
}

#[test]
fn sanitization() {
    for bad in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "ftp://example.com/file",
        "http://",
        "https://",
        "https://example.com/with space",
        "https://example.com/with\\slash",
        "https://example.com/with\x1besc",
        "https://example.com/with\nline",
        "https://example.com/\u{4e2d}",
    ] {
        assert!(!hyperlink(bad), "{bad}");
    }
    let mut engine = Engine::new(Extent::new(32, 3).unwrap(), 0).unwrap();
    engine
        .feed(b"\x1b]8;;https://valid.example/ok\x07A")
        .unwrap();
    let bad = engine.feed(b"\x1b]8;;javascript:alert(1)\x1b\\B").unwrap();
    assert_eq!(bad.unsupported, 1);
    let slash = engine
        .feed(b"\x1b]8;;https://evil.example/a\\b\x07C")
        .unwrap();
    assert_eq!(slash.unsupported, 1);
    let control = engine
        .feed(b"\x1b]8;;https://evil.example/a\nb\x07D")
        .unwrap();
    assert_eq!(control.unsupported, 1);
    let snap = engine.snapshot();
    assert_eq!(snap.links(), vec![String::from("https://valid.example/ok")]);
    assert_eq!(
        snap.cell(Point { x: 0, y: 0 }).unwrap().link,
        NonZeroU8::new(1)
    );
    for x in 1..4 {
        assert_eq!(snap.cell(Point { x, y: 0 }).unwrap().link, None);
    }
}

#[test]
fn bounds() {
    let prefix = "https://login.example.com/auth?token=";
    let exact = format!("{prefix}{}", "a".repeat(2048 - prefix.len()));
    assert_eq!(exact.len(), 2048);
    assert!(hyperlink(&exact));
    let over = format!("{exact}z");
    assert!(!hyperlink(&over));

    let mut engine = Engine::new(Extent::new(80, 4).unwrap(), 4).unwrap();
    let open = format!("\x1b]8;;{exact}\x1b\\L");
    assert_eq!(engine.feed(open.as_bytes()).unwrap().unsupported, 0);
    assert_eq!(engine.snapshot().links(), vec![exact]);
    let reject = format!("\x1b]8;;{over}\x07M");
    assert_eq!(engine.feed(reject.as_bytes()).unwrap().unsupported, 1);
    assert_eq!(
        engine.snapshot().cell(Point { x: 1, y: 0 }).unwrap().link,
        None
    );

    let mut table = Engine::new(Extent::new(80, 3).unwrap(), 4).unwrap();
    for index in 0..LINKS {
        let piece = format!("\x1b]8;;https://example.com/{index}\x07x");
        assert_eq!(table.feed(piece.as_bytes()).unwrap().unsupported, 0);
    }
    assert_eq!(
        table
            .feed(b"\x1b]8;;https://example.com/overflow\x07y\x1b]8;;\x07")
            .unwrap()
            .unsupported,
        1
    );
    let full = table.snapshot();
    assert_eq!(full.links().len(), LINKS);
    assert_eq!(full.cell(Point { x: 64, y: 0 }).unwrap().link, None);

    table
        .feed(b"\r\x1b[2K\x1b]8;;https://example.com/reclaimed\x07z\x1b]8;;\x07")
        .unwrap();
    let reclaimed = table.snapshot();
    assert_eq!(
        reclaimed.links(),
        vec![String::from("https://example.com/reclaimed")]
    );
    assert_eq!(
        reclaimed.cell(Point { x: 0, y: 0 }).unwrap().link,
        NonZeroU8::new(1)
    );
}

#[test]
fn lifecycle() {
    let mut engine = Engine::new(Extent::new(16, 2).unwrap(), 4).unwrap();
    engine
        .feed(b"\x1b]8;;https://example.com/one\x07ONE\x1b]8;;\x07\r\n")
        .unwrap();
    engine
        .feed(b"\x1b]8;;https://example.com/two\x07TWO\x1b]8;;\x07\r\n")
        .unwrap();
    engine.feed(b"THREE").unwrap();
    let live = engine.snapshot();
    assert_eq!(live.links(), vec![String::from("https://example.com/two")]);
    assert_eq!(
        live.cell(Point { x: 0, y: 0 }).unwrap().link,
        NonZeroU8::new(1)
    );
    let scrolled = live.view(1).unwrap();
    assert!(scrolled.links().is_empty());
    assert_eq!(scrolled.cell(Point { x: 0, y: 0 }).unwrap().link, None);

    engine.resize(Extent::new(16, 3).unwrap()).unwrap();
    assert_eq!(
        engine.snapshot().cell(Point { x: 0, y: 0 }).unwrap().link,
        None
    );
    assert_eq!(
        engine.snapshot().cell(Point { x: 0, y: 1 }).unwrap().link,
        NonZeroU8::new(1)
    );
    engine.resize(Extent::new(16, 2).unwrap()).unwrap();
    engine
        .feed(b"\x1b[?1049h\x1b]8;;https://alt.example/p\x07ALT\x1b]8;;\x07")
        .unwrap();
    assert_eq!(
        engine.snapshot().links(),
        vec![String::from("https://alt.example/p")]
    );
    engine.feed(b"\x1b[?1049l").unwrap();
    assert_eq!(
        engine.snapshot().links(),
        vec![String::from("https://example.com/two")]
    );
    engine.feed(b"\x1bc").unwrap();
    assert!(engine.snapshot().links().is_empty());
}

#[test]
fn terminators() {
    for end in ["\x07", "\x1b\\"] {
        let mut engine = Engine::new(Extent::new(40, 2).unwrap(), 0).unwrap();
        let params = format!("id={}", "a".repeat(253));
        let uri = format!("https://{}", "a".repeat(2040));
        let correct = format!("\x1b]8;{params};{uri}{end}A");
        assert_eq!(engine.feed(correct.as_bytes()).unwrap().unsupported, 0);
        assert_eq!(engine.snapshot().links(), vec![uri.clone()]);

        for (params, uri) in [
            (format!("{params}z"), uri.clone()),
            (String::new(), format!("{uri}z")),
            (String::new(), String::from("https://example.com/a\x7f")),
            (String::new(), String::from("https://example.com/a\tb")),
            (String::new(), String::from("https://example.com/a\\b")),
            (String::new(), String::from("file:///ignored")),
        ] {
            let rejected = format!("\x1b]8;{params};{uri}{end}B");
            assert_eq!(engine.feed(rejected.as_bytes()).unwrap().unsupported, 1);
        }
        for x in 1..7 {
            assert_eq!(
                engine.snapshot().cell(Point { x, y: 0 }).unwrap().link,
                None
            );
        }
        let ordinary = format!("\x1b]999;ignored{end}");
        let expected = if end == "\x07" { 1 } else { 2 };
        assert_eq!(
            engine.feed(ordinary.as_bytes()).unwrap().unsupported,
            expected
        );
    }
}

#[test]
fn shrink() {
    let mut engine = Engine::new(Extent::new(16, 4).unwrap(), 0).unwrap();
    engine
        .feed(b"\x1b[4;1H\x1b]8;;https://example.com/primary\x07PAY\x1b[?1049h")
        .unwrap();
    engine
        .feed(b"\x1b[4;1H\x1b]8;;https://example.com/alternate\x07ALT")
        .unwrap();
    engine.resize(Extent::new(16, 2).unwrap()).unwrap();
    let point = Point { x: 0, y: 1 };
    assert_eq!(
        engine.snapshot().cell(point).unwrap().link,
        NonZeroU8::new(1)
    );
    assert_eq!(engine.snapshot().links(), ["https://example.com/alternate"]);
    engine.feed(b"\x1b[?1049l").unwrap();
    assert_eq!(
        engine.snapshot().cell(point).unwrap().link,
        NonZeroU8::new(1)
    );
    assert_eq!(engine.snapshot().links(), ["https://example.com/primary"]);
}

#[test]
fn isolation() {
    let mut engine = Engine::new(Extent::new(16, 2).unwrap(), 0).unwrap();
    engine
        .feed(b"\x1b[?1049h\x1b]8;;https://alt.example\x07A\x1b[?1049lHI")
        .unwrap();
    engine
        .feed(b"\x1b]8;;https://primary.example\x07B")
        .unwrap();
    let snap = engine.snapshot();
    assert_eq!(snap.links(), ["https://primary.example"]);
    assert_eq!(snap.cell(Point { x: 0, y: 0 }).unwrap().link, None);
    assert_eq!(snap.cell(Point { x: 1, y: 0 }).unwrap().link, None);
    assert_eq!(
        snap.cell(Point { x: 2, y: 0 }).unwrap().link,
        NonZeroU8::new(1)
    );

    let mut escaped = Engine::new(Extent::new(16, 2).unwrap(), 0).unwrap();
    assert_eq!(
        escaped
            .feed(b"\x1b\n]8;;https://example.com\x07Click\x1b]8;;\x07")
            .unwrap()
            .unsupported,
        0
    );
    assert_eq!(escaped.snapshot().links(), ["https://example.com"]);
    assert_eq!(
        escaped
            .feed(b"\x1b\x7f]8;;javascript:alert(1)\x07\x1b\xff]8;;javascript:alert(2)\x07")
            .unwrap()
            .unsupported,
        2
    );

    let mut combined = Engine::new(Extent::new(16, 2).unwrap(), 0).unwrap();
    combined
        .feed("\x1b]8;;https://example.com\x07中\x1b]8;;\x07\u{301}".as_bytes())
        .unwrap();
    let view = combined.snapshot();
    assert_eq!(
        view.cell(Point { x: 0, y: 0 }).unwrap().link,
        NonZeroU8::new(1)
    );
    assert_eq!(
        view.cell(Point { x: 1, y: 0 }).unwrap().link,
        NonZeroU8::new(1)
    );
}
