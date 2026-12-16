use super::super::pane::Pane;
use std::time::{Duration, Instant};
use workspace::Id;

#[test]
fn stages() {
    let mut pane = Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
    let mut metrics = protocol::wire::Telemetry::default();
    let (actor, observer, start) = (Id::new(1).unwrap(), Id::new(2).unwrap(), Instant::now());
    pane.admitted((actor, 7), start);
    pane.admitted((actor, 8), start + Duration::from_micros(50));
    pane.written(
        (actor, 7),
        start + Duration::from_micros(300),
        &mut metrics.pty,
    );
    pane.ingest(b"", start + Duration::from_millis(1), &mut metrics)
        .unwrap();
    assert_eq!(metrics.pty.response.samples, 0);
    pane.ingest(b"a", start + Duration::from_millis(5), &mut metrics)
        .unwrap();
    pane.published(
        observer,
        start + Duration::from_millis(6),
        &mut metrics.pty,
        crate::host::metrics::Change::Screen(24),
    );
    assert_eq!(metrics.pty.publish.samples, 0);
    pane.published(
        actor,
        start + Duration::from_micros(5_400),
        &mut metrics.pty,
        crate::host::metrics::Change::Screen(24),
    );
    assert_eq!(
        (metrics.pty.write.samples, metrics.pty.write.total),
        (1, 300)
    );
    assert_eq!(
        (metrics.pty.response.samples, metrics.pty.response.total),
        (1, 4_700)
    );
    assert_eq!(
        (metrics.pty.publish.samples, metrics.pty.publish.total),
        (1, 400)
    );
    assert!(pane.trace.is_none());
}

#[test]
fn expiry() {
    let mut pane = Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
    let mut metrics = protocol::wire::Telemetry::default();
    let (actor, start) = (Id::new(1).unwrap(), Instant::now());
    pane.admitted((actor, 1), start);
    pane.written(
        (actor, 1),
        start + Duration::from_micros(200),
        &mut metrics.pty,
    );
    let late = start + Duration::from_secs(3);
    pane.ingest(b"x", late, &mut metrics).unwrap();
    assert_eq!(metrics.pty.response.samples, 0);
    assert!(pane.trace.is_none());
    let next = late + Duration::from_millis(10);
    pane.admitted((actor, 2), next);
    pane.written(
        (actor, 2),
        next + Duration::from_micros(150),
        &mut metrics.pty,
    );
    pane.ingest(b"y", next + Duration::from_millis(2), &mut metrics)
        .unwrap();
    pane.published(
        actor,
        next + Duration::from_secs(3),
        &mut metrics.pty,
        crate::host::metrics::Change::Screen(24),
    );
    assert_eq!(
        (
            metrics.pty.write.samples,
            metrics.pty.response.samples,
            metrics.pty.publish.samples
        ),
        (2, 1, 0)
    );
    pane.admitted((actor, 3), next + Duration::from_secs(4));
    pane.failed((actor, 3));
    assert!(pane.trace.is_none());
}

#[test]
fn visible() {
    use crate::host::metrics::Change;
    let mut pane = Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
    let mut metrics = protocol::wire::Telemetry::default();
    let actor = Id::new(1).unwrap();
    let id = Id::new(3).unwrap();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    pane.engine.feed(b"\x1b[?1049h").unwrap();
    let (base, _) = pane.frame(id, None, &mut metrics).unwrap();
    pane.admitted((actor, 1), start);
    pane.written((actor, 1), at(2), &mut metrics.pty);
    let quiet = b"\x1b[?25l";
    pane.ingest(quiet, at(4), &mut metrics).unwrap();
    let (next, _) = pane.frame(id, Some(base), &mut metrics).unwrap();
    let change = pane.change(Some(base));
    assert!(matches!(change, Change::Patch(0, false)));
    assert!(
        pane.published(actor, at(5), &mut metrics.pty, change)
            .is_none()
    );
    assert!(pane.trace.is_some());
    let sync = b"\x1b[?2026h";
    pane.ingest(sync, at(6), &mut metrics).unwrap();
    pane.synchronize(at(6));
    pane.synchronize(at(21));
    assert_eq!(pane.profile.timeouts, 0);
    let cursor = b"\x1b[C";
    pane.ingest(cursor, at(21), &mut metrics).unwrap();
    pane.synchronize(at(22));
    pane.synchronize(at(23));
    let profile = pane.summary(id);
    assert!(profile.alternate && profile.synchronized);
    let bytes = (quiet.len() + sync.len() + cursor.len()) as u64;
    assert_eq!(
        [profile.reads, profile.rx, profile.holds, profile.timeouts],
        [3, bytes, 1, 1]
    );
    assert_eq!(
        (
            profile.write.total,
            profile.response.total,
            profile.publish.total
        ),
        (2000, 2000, 1000)
    );
    pane.frame(id, Some(next), &mut metrics).unwrap();
    let change = pane.change(Some(next));
    assert!(matches!(change, Change::Patch(0, true)));
    let sample = pane
        .published(actor, at(24), &mut metrics.pty, change)
        .unwrap();
    assert_eq!(
        [sample.write, sample.response, sample.visible, sample.held],
        [2000, 2000, 22000, 16000]
    );
    assert_eq!(
        [
            sample.reads,
            sample.bytes,
            sample.frames,
            u64::from(sample.rows)
        ],
        [3, bytes, 2, 0]
    );
    assert!(sample.alternate && sample.synchronized && !sample.screen);
    assert_eq!(metrics.pty.publish.samples, 1);
    pane.ingest(b"\x1b[?2026l", at(25), &mut metrics).unwrap();
    pane.synchronize(at(25));
    assert!(!pane.summary(id).synchronized);
}

#[test]
fn backoff() {
    let mut pane = Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
    let mut metrics = protocol::wire::Telemetry::default();
    let start = Instant::now() - Duration::from_secs(1);
    let at = |ms| start + Duration::from_millis(ms);
    for (open, end) in [(0, 16), (20, 24), (30, 31)] {
        pane.ingest(b"\x1b[?2026h", at(open), &mut metrics).unwrap();
        pane.synchronize(at(open));
        assert_eq!(pane.release(), Some(at(end)));
        pane.synchronize(at(end));
        assert!(pane.released);
        pane.synchronize(at(end + 1));
        pane.ingest(b"\x1b[?2026l", at(end + 2), &mut metrics)
            .unwrap();
        pane.synchronize(at(end + 2));
    }
    assert_eq!(pane.streak, 3);
    pane.ingest(b"\x1b[?2026h", at(40), &mut metrics).unwrap();
    pane.synchronize(at(40));
    assert_eq!(pane.held, Some(at(40)));
    assert!(pane.released && !pane.holding());
    assert_eq!(pane.release(), None);
    pane.synchronize(at(41));
    pane.ingest(b"\x1b[?2026l", at(42), &mut metrics).unwrap();
    pane.synchronize(at(42));
    assert_eq!(pane.streak, 3);
    assert_eq!([pane.profile.holds, pane.profile.timeouts], [3, 3]);
}

#[test]
fn recovery() {
    let mut pane = Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
    let mut metrics = protocol::wire::Telemetry::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    pane.streak = 1;
    pane.ingest(b"\x1b[?2026h", start, &mut metrics).unwrap();
    pane.synchronize(start);
    assert_eq!(pane.release(), Some(at(4)));
    pane.ingest(b"\x1b[?2026l", at(3), &mut metrics).unwrap();
    pane.synchronize(at(3));
    assert_eq!(pane.streak, 0);
    pane.streak = 3;
    pane.ingest(b"ordinary", at(4), &mut metrics).unwrap();
    pane.synchronize(at(4));
    assert_eq!(pane.streak, 3);
    pane.ingest(b"\x1b[?2026hatomic\x1b[?2026l", at(5), &mut metrics)
        .unwrap();
    pane.synchronize(at(5));
    assert_eq!(pane.streak, 0);
    pane.ingest(b"\x1b[?2026h", at(6), &mut metrics).unwrap();
    pane.synchronize(at(6));
    assert_eq!(pane.release(), Some(at(22)));
    assert_eq!([pane.profile.holds, pane.profile.timeouts], [2, 0]);
}
