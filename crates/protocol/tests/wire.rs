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
    assert!(
        serde_json::to_value(&state)
            .unwrap()
            .get("telemetry")
            .is_none()
    );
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
    value["unexpected"] = true.into();
    assert!(serde_json::from_value::<wire::Histogram>(value).is_err());
}
