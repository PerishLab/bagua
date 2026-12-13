use protocol::{
    Failure,
    wire::{self, Message, Patch, Screen, Span},
};
use terminal::{Engine, Extent, Revision};
use workspace::Id;

fn base() -> (Id, Screen, Vec<u8>) {
    let pane = Id::new(3).unwrap();
    let extent = Extent::new(4, 3).unwrap();
    let mut engine = Engine::new(extent, 8).unwrap();
    engine.feed(b"abcd").unwrap();
    let screen = Screen::from(&engine.snapshot());
    let encoded = wire::encode(
        &Message::Screen {
            pane,
            state: screen.clone(),
        },
        wire::FRAME,
    )
    .unwrap();
    (pane, screen, encoded)
}

#[test]
fn oversized() {
    let (_, _, encoded) = base();
    let mut payload = encoded[4..].to_vec();
    payload[42..44].copy_from_slice(&(terminal::COLUMNS + 1).to_be_bytes());
    assert_eq!(wire::unpack::<Message>(&payload), Err(Failure::Payload));

    let mut payload = encoded[4..].to_vec();
    payload[44..46].copy_from_slice(&(terminal::ROWS + 1).to_be_bytes());
    assert_eq!(wire::unpack::<Message>(&payload), Err(Failure::Payload));

    let mut payload = encoded[4..].to_vec();
    payload[42..44].copy_from_slice(&u16::MAX.to_be_bytes());
    payload[44..46].copy_from_slice(&16_111_u16.to_be_bytes());
    assert_eq!(wire::unpack::<Message>(&payload), Err(Failure::Payload));
}

#[test]
fn amplification() {
    let (pane, screen, _) = base();
    let cell = screen.cells[0];
    let mut bad = Patch {
        bytes: 4,
        unsupported: 0,
        bells: 0,
        base: screen.revision,
        revision: screen.revision,
        extent: screen.extent,
        cursor: screen.cursor,
        modes: screen.modes,
        wrapped: vec![false; 3],
        rows: Vec::new(),
    };
    assert_eq!(bad.apply(&screen), Err(Failure::Payload));
    let stale = wire::encode(
        &Message::Patch {
            pane,
            state: bad.clone(),
        },
        wire::FRAME,
    )
    .unwrap();
    assert_eq!(wire::unpack::<Message>(&stale[4..]), Err(Failure::Payload));

    bad.revision = Revision::new(screen.revision.value() + 1);
    bad.rows = (0..4)
        .map(|_| Span {
            row: 0,
            start: 0,
            cells: vec![cell; 4],
        })
        .collect();
    let overflow = wire::encode(&Message::Patch { pane, state: bad }, wire::FRAME).unwrap();
    assert_eq!(
        wire::unpack::<Message>(&overflow[4..]),
        Err(Failure::Payload)
    );
}

#[test]
fn corruption() {
    let (_, _, encoded) = base();

    let mut padded = encoded[4..].to_vec();
    padded[55] = 0b1000_0000;
    assert_eq!(wire::unpack::<Message>(&padded), Err(Failure::Payload));

    let mut stamp = encoded[4..63].to_vec();
    stamp.extend_from_slice(&[0xff, 0x00, 0xff, 0x00, 0x88]);
    assert_eq!(wire::unpack::<Message>(&stamp), Err(Failure::Payload));

    let mut ascii = encoded[4..63].to_vec();
    ascii.extend_from_slice(&[0x41, 0x80, 0x87]);
    assert_eq!(wire::unpack::<Message>(&ascii), Err(Failure::Payload));

    let mut utf8 = encoded[4..63].to_vec();
    utf8.extend_from_slice(&[0x22, 0xff, 0xfe, 0x86]);
    assert_eq!(wire::unpack::<Message>(&utf8), Err(Failure::Payload));

    let instance = [0_u8; 16];
    let hello = serde_json::json!({
        "Hello": {
            "version": 1,
            "capabilities": { "replay": true, "context": true },
            "pane": 3,
            "instance": instance,
            "pid": 42,
            "exited": null
        }
    });
    let event: wire::keeper::Event = serde_json::from_value(hello).unwrap();
    match event {
        wire::keeper::Event::Hello { capabilities, .. } => assert!(!capabilities.binary),
        _ => panic!("expected hello"),
    }
}

#[test]
fn receipts() {
    use wire::keeper::{Event, LIMIT, Request};
    let write = Request::Write(vec![0, 1, 255]);
    let frame = wire::encode(&write, LIMIT).unwrap();
    assert_eq!(wire::unpack::<Request>(&frame[4..]).unwrap(), write);
    let written = Event::Written(32768);
    let mut frame = wire::encode(&written, LIMIT).unwrap();
    assert_eq!(wire::unpack::<Event>(&frame[4..]).unwrap(), written);
    assert!(wire::unpack::<Event>(&frame[4..frame.len() - 1]).is_err());
    frame.push(0);
    assert!(wire::unpack::<Event>(&frame[4..]).is_err());
}
