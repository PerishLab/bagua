use protocol::{
    Command, Failure, Request,
    wire::{self, Decoder},
};

#[test]
fn fragmentation() {
    let request = Request::new(Command::create(80, 24).unwrap());
    let frame = wire::encode(&request, wire::REQUEST).unwrap();
    let mut decoder = Decoder::new(wire::REQUEST);
    for byte in &frame[..frame.len() - 1] {
        decoder.push(&[*byte]).unwrap();
        assert_eq!(decoder.take::<Request>().unwrap(), None);
    }
    decoder.push(&frame[frame.len() - 1..]).unwrap();
    assert_eq!(decoder.take::<Request>().unwrap(), Some(request.clone()));
    assert!(decoder.empty());
    let frames = frame.repeat(2);
    decoder.push(&frames).unwrap();
    assert_eq!(decoder.take::<Request>().unwrap(), Some(request.clone()));
    assert_eq!(decoder.take::<Request>().unwrap(), Some(request));
}

#[test]
fn bounds() {
    for size in [0_u32, wire::REQUEST as u32 + 1, u32::MAX] {
        let mut decoder = Decoder::new(wire::REQUEST);
        assert_eq!(decoder.push(&size.to_be_bytes()), Err(Failure::Payload));
    }
    let mut decoder = Decoder::new(1);
    assert_eq!(decoder.push(&[0; 6]), Err(Failure::Payload));
    assert_eq!(wire::encode(&"long", 1), Err(Failure::Payload));
}

#[test]
fn identities() {
    let values = [
        r#"{"version":1,"id":0,"command":"Capabilities","actor":1}"#,
        r#"{"version":1,"id":1,"command":"Unknown"}"#,
        r#"{"version":1,"id":1,"command":{"Workspace":{"Split":{"pane":1,"split":{"axis":"Columns","ratio":0}}}}}"#,
        r#"{"version":1,"id":1,"command":{"Workspace":{"Split":{"pane":1,"split":{"axis":"Columns","ratio":1000}}}}}"#,
        r#"{"version":1,"id":1,"command":{"Inspect":0}}"#,
    ];
    for value in values {
        assert!(serde_json::from_str::<Request>(value).is_err(), "{value}");
    }
    let request: Request =
        serde_json::from_str(r#"{"version":0,"id":1,"command":"Capabilities"}"#).unwrap();
    assert_eq!(request.check(), Err(Failure::Version));
}

#[test]
fn greeting() {
    let mut value = serde_json::json!({
        "Hello": {
            "version": protocol::VERSION,
            "client": 1,
            "canvas": workspace::Geometry::new(80, 24).unwrap()
        }
    });
    let hello: wire::Message = serde_json::from_value(value.clone()).unwrap();
    assert!(matches!(
        hello,
        wire::Message::Hello {
            isolated: false,
            ..
        }
    ));
    value["Hello"]["isolated"] = true.into();
    let hello: wire::Message = serde_json::from_value(value).unwrap();
    let mut decoder = Decoder::new(wire::FRAME);
    decoder
        .push(&wire::encode(&hello, wire::FRAME).unwrap())
        .unwrap();
    assert!(matches!(
        decoder.take().unwrap(),
        Some(wire::Message::Hello { isolated: true, .. })
    ));
}

#[test]
fn diagnostics() {
    let instance = [0u8; 16];
    let mut value = serde_json::json!({
        "instance": instance, "clients": 1, "sessions": 2, "panes": 3, "draining": false
    });
    let mut state: wire::Diagnostics = serde_json::from_value(value.clone()).unwrap();
    assert!(!state.isolated);
    assert_eq!(state.telemetry, None);
    assert_eq!(state.orphans, 0);
    let encoded = serde_json::to_value(&state).unwrap();
    assert!(encoded.get("telemetry").is_none());
    assert!(encoded.get("orphans").is_none());
    state.isolated = true;
    state.telemetry = Some(
        serde_json::from_value(serde_json::json!({
            "host": { "ticks": 3 }, "pty": { "tx": 4 }, "ipc": { "highwater": 5 }
        }))
        .unwrap(),
    );
    let telemetry = state.telemetry.as_ref().unwrap();
    assert_eq!(telemetry.host.ticks, 3);
    assert_eq!(telemetry.host.tick, wire::Histogram::default());
    assert_eq!(telemetry.pty.tx, 4);
    assert_eq!(telemetry.terminal, wire::Engine::default());
    assert_eq!(telemetry.ipc.peak, 5);
    let encoded = serde_json::to_vec(&state).unwrap();
    assert_eq!(
        serde_json::from_slice::<wire::Diagnostics>(&encoded).unwrap(),
        state
    );
    value["unexpected"] = true.into();
    assert!(serde_json::from_value::<wire::Diagnostics>(value.clone()).is_err());
    value.as_object_mut().unwrap().remove("unexpected");
    value["telemetry"] = serde_json::json!({ "host": { "unexpected": 1 } });
    assert!(serde_json::from_value::<wire::Diagnostics>(value).is_err());
}

#[test]
fn quantiles() {
    let mut histogram = wire::Histogram::default();
    assert_eq!(histogram.quantile(500), 0);
    histogram.record(0);
    assert_eq!(histogram.quantile(500), 0);
    for value in [2; 49]
        .into_iter()
        .chain([8; 45])
        .chain([16; 4])
        .chain([32_768])
    {
        histogram.record(value);
    }
    assert_eq!(histogram.samples, 100);
    assert_eq!(histogram.total, 33_290);
    assert_eq!(histogram.peak, 32_768);
    assert_eq!(histogram.buckets[15], 1);
    assert_eq!(histogram.quantile(0), 1);
    assert_eq!(histogram.quantile(500), 3);
    assert_eq!(histogram.quantile(950), 15);
    assert_eq!(histogram.quantile(990), 31);
    assert_eq!(histogram.quantile(1001), 32_768);
    histogram.record(u64::MAX);
    assert_eq!(histogram.total, u64::MAX);
    assert_eq!(histogram.quantile(1000), u64::MAX);

    let mut value = serde_json::to_value(histogram).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 4);
    assert_eq!(
        serde_json::from_value::<wire::Histogram>(value.clone()).unwrap(),
        histogram
    );
    value["unexpected"] = true.into();
    assert!(serde_json::from_value::<wire::Histogram>(value).is_err());
}

#[test]
fn binary() {
    let pane = workspace::Id::new(3).unwrap();
    let extent = terminal::Extent::new(80, 24).unwrap();
    let mut engine = terminal::Engine::new(extent, 64).unwrap();
    engine
        .feed(b"\x1b[1;38;5;42;48;2;10;20;30mhello\x1b[0m \xe4\xb8\xad\xe6\x96\x87 ")
        .unwrap();
    engine
        .feed(b"\x1b]8;;https://example.com/path\x07link\x1b]8;;\x07")
        .unwrap();
    let base = wire::Screen::from(&engine.snapshot());
    let full = wire::Message::Screen {
        pane,
        state: base.clone(),
    };
    let encoded = wire::encode(&full, wire::FRAME).unwrap();
    assert_eq!(encoded[4], wire::MAGIC);
    assert!(encoded.len() < 4096);
    assert_eq!(wire::unpack::<wire::Message>(&encoded[4..]).unwrap(), full);

    let legacy = wire::legacy(&full, wire::FRAME).unwrap();
    assert_ne!(legacy[4], wire::MAGIC);
    assert_eq!(wire::unpack::<wire::Message>(&legacy[4..]).unwrap(), full);

    engine.settle();
    engine.feed(b"z").unwrap();
    let next = engine.snapshot();
    let (start, end) = engine.dirty(0).unwrap();
    let cells = (start..end)
        .map(|x| next.cell(terminal::Point { x, y: 0 }).unwrap())
        .collect();
    let patch = wire::Patch {
        bytes: 64,
        unsupported: 0,
        bells: 0,
        base: base.revision,
        revision: next.revision(),
        extent,
        cursor: next.cursor(),
        modes: next.modes(),
        wrapped: (0..extent.height()).map(|y| next.wrapped(y)).collect(),
        rows: vec![wire::Span {
            row: 0,
            start,
            cells,
        }],
    };
    let delta = wire::Message::Patch {
        pane,
        state: patch.clone(),
    };
    let compact = wire::encode(&delta, wire::FRAME).unwrap();
    assert!(compact.len() < 200);
    assert_eq!(wire::unpack::<wire::Message>(&compact[4..]).unwrap(), delta);
    let merged = patch.apply(&base).unwrap();
    let mut expected = wire::Screen::from(&next);
    expected.bytes = 64;
    assert_eq!(merged, expected);

    for cut in 0..compact.len() - 4 {
        assert_eq!(
            wire::unpack::<wire::Message>(&compact[4..4 + cut]),
            Err(Failure::Payload)
        );
    }
}

#[test]
fn envelopes() {
    let pane = workspace::Id::new(5).unwrap();
    let session = workspace::Id::new(1).unwrap();
    let geometry = workspace::Geometry::new(120, 40).unwrap();
    let scope = wire::Scope {
        host: [7; 16],
        pane,
        epoch: 9,
    };
    let requests = [
        Request::new(Command::Send {
            pane,
            input: protocol::Input::Text("abc".into()),
        }),
        Request::new(Command::Send {
            pane,
            input: protocol::Input::Paste("line1\nline2".into()),
        }),
        Request::new(Command::Send {
            pane,
            input: protocol::Input::Key(terminal::Key::Modified {
                code: 97,
                modifiers: terminal::Modifiers {
                    shift: true,
                    alt: false,
                    control: true,
                },
            }),
        }),
        Request::new(Command::Send {
            pane,
            input: protocol::Input::Mouse(terminal::Mouse {
                position: terminal::Point { x: 4, y: 9 },
                action: terminal::Action::Wheel(terminal::Direction::Up),
                modifiers: terminal::Modifiers::default(),
            }),
        }),
        Request::new(Command::History {
            pane,
            read: wire::Read {
                ticket: 3,
                back: 12,
                scope: Some(scope),
                top: Some(44),
                column: 2,
            },
        }),
        Request::new(Command::Workspace(workspace::Operation::Resize {
            session,
            geometry,
        })),
        Request::new(Command::Inspect(pane)),
        Request::new(Command::Describe(pane)),
        Request::new(Command::Capabilities),
        Request::new(Command::Status),
        Request::new(Command::Shutdown),
        Request::new(Command::Reap),
    ];
    for item in requests {
        let frame = wire::encode(&item, wire::REQUEST).unwrap();
        assert_eq!(wire::unpack::<Request>(&frame[4..]).unwrap(), item);
    }

    let chunk = vec![b'x'; 4096];
    let output = wire::keeper::Event::Output(chunk.clone());
    let raw = wire::encode(&output, wire::keeper::LIMIT).unwrap();
    assert_eq!(raw.len(), chunk.len() + 6);
    assert_eq!(
        wire::unpack::<wire::keeper::Event>(&raw[4..]).unwrap(),
        output
    );
}

#[test]
fn example() {
    let readme = std::fs::read_to_string("../../README.md").unwrap();
    let line = readme
        .lines()
        .find(|line| line.starts_with(r#"{"version":"#))
        .unwrap();
    let request: Request = serde_json::from_str(line).unwrap();
    assert_eq!(request, Request::new(Command::create(80, 24).unwrap()));
    assert!(request.check().is_ok());
}
