use super::*;

#[test]
fn measurement() {
    let mut output = Output::default();
    output.metrics.flush.record(500_000);
    assert_eq!(output.measure().flush.peak, 500_000);
    output.metrics.flush.record(40_000);
    output.metrics.flush.record(40_000);
    let window = output.measure().flush;
    assert_eq!(window.samples, 2);
    assert_eq!(window.peak, 40_000);
    assert_eq!(window.quantile(990), 40_000);
    assert_eq!(output.metrics().flush.peak, 500_000);
    assert_eq!(output.metrics().flush.samples, 3);
    assert_eq!(output.measure().flush.samples, 0);
}

#[derive(Default)]
struct Slow {
    bytes: Vec<u8>,
    blocked: bool,
}

impl Write for Slow {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.blocked = !self.blocked;
        if self.blocked {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let count = bytes.len().min(1);
        self.bytes.extend_from_slice(&bytes[..count]);
        Ok(count)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn framing() {
    let mut output = Output::default();
    let mut writer = Slow::default();
    let frame = "\x1b[2J中\x1b[0m".as_bytes();
    output.offer(frame.into()).unwrap();
    output.flush(&mut writer).unwrap();
    output.flush(&mut writer).unwrap();
    assert_eq!(writer.bytes, b"\x1b");
    output.offer(b"old".to_vec()).unwrap();
    assert!(output.copy(&Copy(b"\x1b]52;c;QQ==\x1b\\".to_vec())));
    output.offer(b"new".to_vec()).unwrap();
    for _ in 0..200 {
        output.flush(&mut writer).unwrap();
    }
    assert_eq!(
        writer.bytes,
        [frame, b"\x1b]52;c;QQ==\x1b\\", b"new"].concat()
    );
    assert_eq!(output.count, 0);
    assert_eq!(output.bytes, 0);
}

#[test]
fn custody() {
    let mut output = Output::default();
    let copy = Copy(vec![b'x'; 524_288]);
    for _ in 0..4 {
        assert!(output.copy(&copy));
    }
    let mut writer = Slow::default();
    output.flush(&mut writer).unwrap();
    output.flush(&mut writer).unwrap();
    assert!(!output.copy(&Copy(vec![b'y'])));
    assert_eq!(output.count, 4);
    assert_eq!(output.bytes, 2_097_152);
    let mut bytes = Vec::new();
    output.offer(b"droppable".to_vec()).unwrap();
    output.drain(&mut bytes).unwrap();
    assert_eq!(bytes.len(), 2_097_151);
    assert!(bytes.iter().all(|byte| *byte == b'x'));
    assert_eq!(output.count, 0);
}

#[test]
fn failure() {
    let mut output = Output::default();
    assert!(output.copy(&Copy(b"reliable".to_vec())));
    let mut storage = [];
    let mut closed = &mut storage[..];
    assert!(output.flush(&mut closed).is_err());
    assert_eq!(output.count, 1);
    assert_eq!(output.bytes, 8);
    let mut bytes = Vec::new();
    output.drain(&mut bytes).unwrap();
    assert_eq!(bytes, b"reliable");
}
fn paint(text: &str, bar: &str) -> Paint {
    Paint {
        tracking: terminal::Tracking::Drag,
        rows: vec![
            format!("\x1b[0m\x1b[1;1H{text:12}\x1b[0m"),
            format!("\x1b[0m\x1b[2;1H{bar:12}\x1b[0m"),
        ],
        cursor: None,
        extent: terminal::Extent::new(12, 2).unwrap(),
    }
}

#[test]
fn cursor() {
    use crate::tty::{ENTER, LEAVE};
    use terminal::Point;

    assert!(ENTER.starts_with(b"\x1b[?12;25s\x1b[?1049h"));
    assert!(LEAVE.ends_with(b"\x1b[?1049l\x1b[?12h\x1b[?25h\x1b[?12;25r"));
    let mut bytes = ENTER.to_vec();
    let mut output = Output::default();
    for cursor in [
        Some(Point { x: 0, y: 0 }),
        Some(Point { x: 2, y: 1 }),
        None,
        Some(Point { x: 2, y: 1 }),
    ] {
        let mut frame = paint("A", "X");
        frame.cursor = cursor;
        output.present(frame).unwrap();
        output.flush(&mut bytes).unwrap();
    }
    bytes.extend_from_slice(LEAVE);
    let bytes = String::from_utf8(bytes).unwrap();
    assert_eq!(bytes.matches("\x1b[?12l").count(), 1);
    assert_eq!(bytes.matches("\x1b[?12h").count(), 1);
    assert_eq!(bytes.matches("\x1b[?25l").count(), 2);
    assert_eq!(bytes.matches("\x1b[?25h").count(), 3);
    assert!(bytes.contains("\x1b[2;3H\x1b[?2026l"));
    assert!(bytes.contains("\x1b[2;3H\x1b[?25h\x1b[?2026l"));
}

#[test]
fn chunks() {
    let mut output = Output::default();
    let mut frame = paint("A", "X");
    frame.rows[0].push_str(&"A".repeat(131_072));
    let expected = frame.render(None);
    assert!(expected.len() > 131_072);
    assert!(!output.pending());
    assert!(output.copy(&Copy(b"copy".to_vec())));
    assert!(output.pending());
    output.present(frame).unwrap();

    let mut bytes = Vec::new();
    output.flush(&mut bytes).unwrap();
    assert!(!output.pending());
    assert_eq!(&bytes[..4], b"copy");
    assert_eq!(&bytes[4..], expected);
    assert!(bytes.ends_with(b"\x1b[?2026l"));
    assert!(output.baseline.is_some());
    assert_eq!(output.metrics().frames, 1);
    assert_eq!(output.metrics().bytes, bytes.len() as u64);
    assert_eq!(output.metrics().splits, 2);
    assert_eq!(output.metrics().flush.samples, 1);
}

#[test]
fn partial() {
    let mut output = Output::default();
    let original = paint("A", "X");
    let frame = paint("B", "X");
    let expected = frame.render(Some(&original));
    output.present(original.clone()).unwrap();
    output.flush(&mut Vec::new()).unwrap();
    output.present(frame.clone()).unwrap();

    let mut writer = Slow {
        bytes: Vec::new(),
        blocked: true,
    };
    output.flush(&mut writer).unwrap();
    assert_eq!(writer.bytes, &expected[..1]);
    assert!(output.pending());
    assert_eq!(output.active.as_ref().unwrap().offset, 1);
    assert_eq!(output.baseline.as_ref().unwrap().rows, original.rows);
    assert_eq!(output.metrics().frames, 1);

    assert!(output.copy(&Copy(b"copy".to_vec())));
    output.flush(&mut writer.bytes).unwrap();
    assert!(!output.pending());
    assert_eq!(&writer.bytes[..expected.len()], expected);
    assert_eq!(&writer.bytes[expected.len()..], b"copy");
    assert_eq!(output.baseline.as_ref().unwrap().rows, frame.rows);
    assert_eq!(output.metrics().frames, 2);
}

#[test]
fn baseline() {
    let mut output = Output::default();
    let mut writer = Slow::default();
    let first = paint("A", "X").render(None);
    output.present(paint("A", "X")).unwrap();
    output.flush(&mut writer).unwrap();
    output.flush(&mut writer).unwrap();
    assert!(output.baseline.is_none());
    output.present(paint("B", "X")).unwrap();
    let effect = b"\x1b]52;c;QQ==\x1b\\";
    assert!(output.copy(&Copy(effect.to_vec())));
    output.present(paint("B", "Y")).unwrap();
    for _ in 0..2000 {
        output.flush(&mut writer).unwrap();
    }
    assert_eq!(&writer.bytes[..first.len()], first);
    assert_eq!(
        &writer.bytes[first.len()..first.len() + effect.len()],
        effect
    );
    let mut engine = terminal::Engine::new(terminal::Extent::new(12, 2).unwrap(), 0).unwrap();
    for chunk in writer.bytes.chunks(terminal::CHUNK) {
        engine.feed(chunk).unwrap();
    }
    assert_eq!(
        engine
            .snapshot()
            .cell(terminal::Point { x: 0, y: 0 })
            .unwrap()
            .text,
        "B"
    );
    assert_eq!(
        engine
            .snapshot()
            .cell(terminal::Point { x: 0, y: 1 })
            .unwrap()
            .text,
        "Y"
    );
    output.present(paint("B", "Y")).unwrap();
    let mut bytes = Vec::new();
    output.flush(&mut bytes).unwrap();
    assert!(bytes.is_empty());
    output.present(paint("B", "Z")).unwrap();
    output.flush(&mut bytes).unwrap();
    assert_eq!(bytes.windows(3).filter(|bytes| *bytes == b";1H").count(), 1);
    assert!(!bytes.windows(4).any(|bytes| bytes == b"\x1b[2J"));
}

#[test]
fn modes() {
    let mut output = Output::default();
    let mut first = paint("A", "X");
    first.tracking = terminal::Tracking::Motion;
    let mut writer = Slow::default();
    output.present(first).unwrap();
    output.flush(&mut writer).unwrap();
    output.flush(&mut writer).unwrap();
    let mut skipped = paint("A", "X");
    skipped.tracking = terminal::Tracking::Disabled;
    output.present(skipped).unwrap();
    output.present(paint("A", "X")).unwrap();
    for _ in 0..2000 {
        output.flush(&mut writer).unwrap();
    }
    let mut engine = terminal::Engine::new(terminal::Extent::new(12, 2).unwrap(), 0).unwrap();
    engine.feed(&writer.bytes).unwrap();
    assert_eq!(engine.modes().tracking, terminal::Tracking::Drag);
    assert!(writer.bytes.windows(8).any(|bytes| bytes == b"\x1b[?1003h"));
    let mut disabled = paint("A", "X");
    disabled.tracking = terminal::Tracking::Disabled;
    output.present(disabled).unwrap();
    let mut bytes = Vec::new();
    output.flush(&mut bytes).unwrap();
    assert!(!bytes.windows(3).any(|bytes| bytes == b";1H"));
    engine.feed(&bytes).unwrap();
    assert_eq!(engine.modes().tracking, terminal::Tracking::Disabled);
}
