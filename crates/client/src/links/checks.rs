use super::scan::scan;
use protocol::wire::Screen;
use terminal::{Engine, Extent};

fn screen(columns: u16, rows: u16, text: &str) -> Screen {
    let mut engine = Engine::new(Extent::new(columns, rows).unwrap(), 0).unwrap();
    engine.feed(text.as_bytes()).unwrap();
    Screen::from(&engine.snapshot())
}

#[test]
fn indented() {
    let first =
        "https://accounts.google.com/o/oauth2/v2/auth?access_type=offline&client_id=fixture";
    let first = format!("{first}{}", "x".repeat(89 - first.len()));
    let second = "&redirect_uri=http%3A%2F%2Flocalhost%3A52145%2Foauth-callback&response_type=code";
    let second = format!("{second}&scope={}", "s".repeat(89 - second.len() - 7));
    let third = "&state=fixture";
    for padding in ["", "  "] {
        let text =
            format!(" {first}{padding}\r\n {second}{padding}\r\n {third}\r\n Done with sign-in");
        let screen = screen(92, 6, &text);
        assert!(screen.wrapped.iter().all(|wrap| !wrap));
        assert_eq!(
            scan(&screen, 0..92, 0..6),
            [format!("{first}{second}{third}")]
        );
    }
}

#[test]
fn wrapped() {
    let screen = screen(22, 4, "https://example.org/a/b?c=def");
    assert!(screen.wrapped[0]);
    assert_eq!(
        scan(&screen, 0..22, 0..4),
        ["https://example.org/a/b?c=def"]
    );
}

#[test]
fn anchors() {
    let screen = screen(
        64,
        5,
        "界(https://example.org/a(b)).\r\n\x1b]8;;https://other.test/\x1b\\label\x1b]8;;\x1b\\    https://example.org/a(b)",
    );
    assert_eq!(
        scan(&screen, 0..64, 0..5),
        ["https://example.org/a(b)", "https://other.test/"]
    );
    assert_eq!(scan(&screen, 0..30, 0..1), ["https://example.org/a(b)"]);
    assert_eq!(scan(&screen, 0..10, 1..2), ["https://other.test/"]);
}

#[test]
fn boundaries() {
    let screen = screen(
        24,
        6,
        " https://example.org/a \r\n &avoid=space\r\n https://example.org/b\r\n   &avoid=indent\r\n https://example.org/c\r\n ordinary prose",
    );
    assert_eq!(
        scan(&screen, 0..24, 0..6),
        [
            "https://example.org/c",
            "https://example.org/b",
            "https://example.org/a"
        ]
    );
    assert!(scan(&screen, 0..17, 0..6).is_empty());
}

#[test]
fn bounded() {
    let text = (0..40)
        .map(|index| format!("https://test/{index}\r\n"))
        .collect::<String>();
    let screen = screen(30, 41, &text);
    let found = scan(&screen, 0..30, 0..41);
    assert_eq!(found.len(), 32);
    assert_eq!(found.first().unwrap(), "https://test/39");
    assert_eq!(found.last().unwrap(), "https://test/8");
}
