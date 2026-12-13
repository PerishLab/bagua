use super::*;
use crate::keeper::{Client, Runner};
use protocol::wire::{
    self, Telemetry,
    keeper::{Event, LIMIT, Request},
};
use std::{
    io::{Read, Write as _},
    os::unix::net::UnixStream,
};

fn pair() -> (Pane, UnixStream) {
    let mut pane = Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
    let (client, peer) = Client::paired(true);
    peer.set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    pane.process = Some(Runner::Kept(client));
    (pane, peer)
}

fn expect(peer: &mut UnixStream, data: &[u8]) {
    let frame = wire::encode(&Request::Write(data.to_vec()), LIMIT).unwrap();
    let mut bytes = vec![0; frame.len()];
    peer.read_exact(&mut bytes).unwrap();
    assert_eq!(frame, bytes);
}

fn queue(pane: &mut Pane) {
    pane.input.push_back(Write {
        actor: Id::new(1).unwrap(),
        request: 2,
        bytes: b"abc".to_vec(),
        offset: 0,
    });
}

#[test]
fn ordering() {
    let (mut pane, mut peer) = pair();
    let mut metrics = Telemetry::default();
    pane.replies.extend(b"de");
    assert!(pane.pump(&mut metrics).is_empty());
    expect(&mut peer, b"de");
    queue(&mut pane);
    peer.write_all(&wire::encode(&Event::Written(2), LIMIT).unwrap())
        .unwrap();
    assert!(pane.pump(&mut metrics).is_empty());
    assert_eq!(metrics.pty.tx, 2);
    assert_eq!(pane.input.front().unwrap().offset, 0);
    pane.replies.extend(b"f");
    assert!(pane.pump(&mut metrics).is_empty());
    expect(&mut peer, b"abc");
    peer.write_all(&wire::encode(&Event::Written(1), LIMIT).unwrap())
        .unwrap();
    assert!(pane.pump(&mut metrics).is_empty());
    assert_eq!(metrics.pty.tx, 3);
    assert_eq!(pane.input.front().unwrap().offset, 1);
    assert_eq!(pane.replies.len(), 1);
    peer.write_all(&wire::encode(&Event::Written(2), LIMIT).unwrap())
        .unwrap();
    assert_eq!(
        pane.pump(&mut metrics),
        vec![(Id::new(1).unwrap(), 2, Ok(()))]
    );
    expect(&mut peer, b"f");
    assert_eq!(metrics.pty.tx, 5);
}

#[test]
fn disconnect() {
    for count in [1, 3] {
        let (mut pane, mut peer) = pair();
        let mut metrics = Telemetry::default();
        queue(&mut pane);
        assert!(pane.pump(&mut metrics).is_empty());
        expect(&mut peer, b"abc");
        peer.write_all(&wire::encode(&Event::Written(count), LIMIT).unwrap())
            .unwrap();
        drop(peer);
        let completed = pane.pump(&mut metrics);
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].2.is_ok(), count == 3);
        assert_eq!(metrics.pty.tx, u64::from(count));
        assert!(pane.pump(&mut metrics).is_empty());
    }
}

#[test]
fn chunks() {
    let (mut pane, mut peer) = pair();
    let mut metrics = Telemetry::default();
    queue(&mut pane);
    pane.input
        .front_mut()
        .unwrap()
        .bytes
        .resize(CHUNK + 1, b'x');
    assert!(pane.pump(&mut metrics).is_empty());
    expect(&mut peer, &pane.input.front().unwrap().bytes[..CHUNK]);
    peer.write_all(&wire::encode(&Event::Written(CHUNK as u32), LIMIT).unwrap())
        .unwrap();
    assert!(pane.pump(&mut metrics).is_empty());
    assert_eq!(metrics.pty.tx, CHUNK as u64);
    let mut events = Vec::new();
    assert!(
        pane.process
            .as_ref()
            .unwrap()
            .events(&mut events, true, true)
    );
    drop(events);
    assert!(pane.pump(&mut metrics).is_empty());
    expect(&mut peer, b"x");
    pane.retiring = true;
    let completed = pane.pump(&mut metrics);
    assert_eq!(completed.len(), 1);
    assert!(completed[0].2.is_err());
    assert_eq!(metrics.pty.tx, CHUNK as u64);
    assert!(pane.pump(&mut metrics).is_empty());
}
