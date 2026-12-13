use super::{Failure, Probe, wait};
use std::{sync::mpsc, time::Duration};

const LIMIT: Duration = Duration::from_secs(5);

fn finish(probe: &Probe) {
    assert!(wait(&[probe.event().unwrap()], Some(LIMIT)).unwrap());
}

#[test]
fn pending() {
    let mut probe = Probe::default();
    let (send, receive) = mpsc::channel();
    probe
        .start(move || receive.recv_timeout(LIMIT).unwrap())
        .unwrap();
    assert!(probe.poll().unwrap().is_none());
    assert_eq!(probe.start(|| unreachable!()), Err(Failure::Pending));
    send.send(Ok(pty::Foreground {
        pid: 42,
        session: 17,
        started: 1,
        command: "shell".into(),
        cwd: "C:\\".into(),
    }))
    .unwrap();
    finish(&probe);
    let state = probe.poll().unwrap().unwrap().unwrap();
    assert_eq!(state.pid, 42);
    assert!(probe.event().is_none());
    assert!(probe.poll().unwrap().is_none());
}

#[test]
fn replacement() {
    let mut probe = Probe::default();
    let (send, receive) = mpsc::channel();
    probe
        .start(move || receive.recv_timeout(LIMIT).unwrap())
        .unwrap();
    probe.detach();
    assert_eq!(probe.start(|| unreachable!()), Err(Failure::Pending));
    send.send(Err(pty::Failure::Closed)).unwrap();
    finish(&probe);
    assert!(probe.poll().unwrap().is_none());
    probe.start(|| Err(pty::Failure::Closed)).unwrap();
    finish(&probe);
    assert!(probe.poll().unwrap().unwrap().is_err());
}
