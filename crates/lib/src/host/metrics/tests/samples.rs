use super::*;
#[test]
fn fairness() {
    let mut tracker = Tracker::default();
    for total in 0..32 {
        let pane = if total == 0 { 1 } else { 2 };
        tracker.observe(Client {
            slow: vec![Slow {
                pane,
                total,
                ..Default::default()
            }],
            ..Default::default()
        });
        retain(
            &mut tracker.inputs,
            protocol::wire::Trace {
                pane,
                visible: total,
                ..Default::default()
            },
            |item| item.pane,
        );
    }
    let expected: Vec<_> = std::iter::once(0).chain(17..32).collect();
    let slow = tracker.echo().unwrap().slow;
    assert_eq!(slow.iter().map(|s| s.total).collect::<Vec<_>>(), expected);
    assert_eq!(
        tracker.inputs.iter().map(|s| s.visible).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn compact() {
    let mut host = Host::new();
    let actor = host.connect().unwrap();
    host.tracker.inputs.push_back(Default::default());
    let frame =
        protocol::wire::encode(&Request::new(Command::Legacy), protocol::wire::REQUEST).unwrap();
    assert_eq!(frame[5], 7);
    host.submit(actor, protocol::wire::unpack(&frame[4..]).unwrap())
        .unwrap();
    let mut found = false;
    while let Some(bytes) = host.output(actor) {
        let count = bytes.len();
        if let Message::Status { state, .. } = protocol::wire::unpack(&bytes[4..]).unwrap() {
            let json = serde_json::to_value(state).unwrap();
            assert!(json.get("inputs").is_none() && json.get("profiles").is_none());
            found = true;
        }
        host.consume(actor, count);
    }
    assert!(found);
}
