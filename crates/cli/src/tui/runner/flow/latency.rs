use client::tty::Frame;
use protocol::wire::{Client, Echo, Slow};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use workspace::Id;

const EXPIRY: Duration = Duration::from_secs(2);
const SLOW: u64 = 20_000;
const CAP: usize = 16;
const QUIET: Duration = Duration::from_secs(2);
const PERIOD: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(in crate::tui::runner) struct Tracker {
    keyed: Option<Instant>,
    stage: Option<Stage>,
    echo: Echo,
    previous: Echo,
    pending: Echo,
    slow: VecDeque<Slow>,
    quiet: Option<Instant>,
    since: Option<Instant>,
}

enum Stage {
    Queued {
        pane: Id,
        arrived: Instant,
    },
    Sent {
        pane: Id,
        arrived: Instant,
        sent: Instant,
    },
    Received {
        pane: Id,
        arrived: Instant,
        sent: Instant,
        received: Instant,
        rows: u16,
        priority: bool,
        screen: bool,
    },
    Painted {
        pane: Id,
        send: u64,
        echo: u64,
        wait: u64,
        compose: u64,
        rows: u16,
        priority: bool,
        screen: bool,
    },
}

impl Stage {
    fn pane(&self) -> Id {
        match *self {
            Self::Queued { pane, .. }
            | Self::Sent { pane, .. }
            | Self::Received { pane, .. }
            | Self::Painted { pane, .. } => pane,
        }
    }

    fn expired(&self, now: Instant) -> bool {
        match *self {
            Self::Queued { arrived, .. } => now.saturating_duration_since(arrived) >= EXPIRY,
            Self::Sent { sent, .. } => now.saturating_duration_since(sent) >= EXPIRY,
            Self::Received { received, .. } => now.saturating_duration_since(received) >= EXPIRY,
            Self::Painted { .. } => false,
        }
    }
}

impl Tracker {
    pub fn keyed(&mut self, at: Instant) {
        self.keyed = Some(at);
    }

    pub fn pane(&self) -> Option<Id> {
        self.stage.as_ref().map(Stage::pane)
    }

    pub fn cancel(&mut self) {
        self.stage = None;
        self.keyed = None;
    }

    pub fn admit(&mut self, pane: Id, now: Instant) {
        let arrived = self.keyed.take().unwrap_or(now);
        let replace = self
            .stage
            .as_ref()
            .is_none_or(|stage| stage.pane() != pane || stage.expired(now));
        if replace {
            self.stage = Some(Stage::Queued { pane, arrived });
        }
    }

    pub fn flushed(&mut self, now: Instant) {
        if let Some(Stage::Queued { pane, arrived }) = self.stage {
            self.stage = Some(Stage::Sent {
                pane,
                arrived,
                sent: now,
            });
        }
    }

    pub fn received(&mut self, pane: Id, meta: (u16, bool, bool), now: Instant) {
        let Some(Stage::Sent {
            pane: target,
            arrived,
            sent,
        }) = self.stage
        else {
            return;
        };
        if target != pane {
            return;
        }
        if now.saturating_duration_since(sent) >= EXPIRY {
            self.stage = None;
            return;
        }
        let (rows, priority, screen) = meta;
        self.stage = Some(Stage::Received {
            pane,
            arrived,
            sent,
            received: now,
            rows,
            priority,
            screen,
        });
    }

    pub fn painted(&mut self, compose: u64, now: Instant) {
        let Some(Stage::Received {
            pane,
            arrived,
            sent,
            received,
            rows,
            priority,
            screen,
        }) = self.stage
        else {
            return;
        };
        self.stage = Some(Stage::Painted {
            pane,
            send: micros(sent.saturating_duration_since(arrived)),
            echo: micros(received.saturating_duration_since(sent)),
            wait: micros(now.saturating_duration_since(received)),
            compose,
            rows,
            priority,
            screen,
        });
    }

    pub fn written(&mut self, frame: Frame, now: Instant) -> Option<Slow> {
        let Some(Stage::Painted {
            pane,
            send,
            echo,
            wait,
            compose,
            rows,
            priority,
            screen,
        }) = self.stage
        else {
            return None;
        };
        self.stage = None;
        let paint = compose.saturating_add(frame.render);
        let write = frame.write;
        let total = send
            .saturating_add(echo)
            .saturating_add(wait)
            .saturating_add(paint)
            .saturating_add(write);
        record(&mut self.echo, [send, echo, wait, paint, write, total]);
        record(&mut self.pending, [send, echo, wait, paint, write, total]);
        self.quiet = Some(now + QUIET);
        self.since.get_or_insert(now + PERIOD);
        if total < SLOW {
            return None;
        }
        let sample = Slow {
            pane: pane.value(),
            send,
            echo,
            wait,
            paint,
            write,
            total,
            rows,
            bytes: frame.bytes,
            priority,
            screen,
        };
        if self.slow.len() >= CAP {
            self.slow.pop_front();
        }
        self.slow.push_back(sample);
        Some(sample)
    }

    pub fn interval(&mut self) -> Echo {
        self.echo.interval(&mut self.previous)
    }

    pub fn deadline(&self) -> Option<Instant> {
        match (self.quiet, self.since) {
            (Some(quiet), Some(since)) => Some(quiet.min(since)),
            (quiet, since) => quiet.or(since),
        }
    }

    pub fn report(&mut self, now: Instant, force: bool) -> Option<Client> {
        if self.pending.total.samples == 0 && self.slow.is_empty() {
            return None;
        }
        if !force && self.deadline().is_some_and(|at| now < at) {
            return None;
        }
        self.quiet = None;
        self.since = None;
        Some(Client {
            echo: std::mem::take(&mut self.pending),
            slow: self.slow.drain(..).collect(),
        })
    }
}

fn record(target: &mut Echo, values: [u64; 6]) {
    target.send.record(values[0]);
    target.echo.record(values[1]);
    target.wait.record(values[2]);
    target.paint.record(values[3]);
    target.write.record(values[4]);
    target.total.record(values[5]);
}

pub(in crate::tui::runner) fn micros(elapsed: Duration) -> u64 {
    elapsed.as_micros().min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments() {
        let mut tracker = Tracker::default();
        let pane = Id::new(5).unwrap();
        let base = Instant::now();
        let at = |micros| base + Duration::from_micros(micros);
        tracker.keyed(at(0));
        tracker.admit(pane, at(50));
        tracker.flushed(at(200));
        tracker.received(pane, (2, true, false), at(25_200));
        tracker.painted(300, at(25_500));
        let frame = Frame {
            render: 400,
            write: 600,
            bytes: 128,
        };
        let slow = tracker.written(frame, at(26_500)).unwrap();
        assert_eq!(slow.pane, 5);
        assert_eq!(slow.send, 200);
        assert_eq!(slow.echo, 25_000);
        assert_eq!(slow.wait, 300);
        assert_eq!(slow.paint, 700);
        assert_eq!(slow.write, 600);
        assert_eq!(slow.total, 26_800);
        assert_eq!(slow.rows, 2);
        assert_eq!(slow.bytes, 128);
        assert!(slow.priority);
        assert!(!slow.screen);
        assert!(tracker.report(at(26_500), false).is_none());
        let report = tracker.report(at(2_026_500), false).unwrap();
        assert_eq!(report.echo.total.samples, 1);
        assert_eq!(report.slow, vec![slow]);
        assert!(tracker.report(at(2_026_500), false).is_none());
    }

    #[test]
    fn expiry() {
        let mut tracker = Tracker::default();
        let pane = Id::new(7).unwrap();
        let base = Instant::now();
        tracker.admit(pane, base);
        tracker.flushed(base + Duration::from_micros(100));
        tracker.received(pane, (1, false, true), base + Duration::from_secs(3));
        tracker.painted(100, base + Duration::from_secs(3));
        assert!(
            tracker
                .written(Frame::default(), base + Duration::from_secs(3))
                .is_none()
        );
        assert_eq!(tracker.interval().total.samples, 0);
    }
}
