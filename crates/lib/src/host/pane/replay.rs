use super::Pane;
use protocol::{
    Failure,
    wire::{self, Message},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use terminal::Revision;
use workspace::Id;

const WINDOW: Duration = Duration::from_millis(500);
const QUIET: Duration = Duration::from_millis(45);
const LIMIT: Duration = Duration::from_millis(900);

#[derive(Clone, Copy)]
pub(in crate::host) struct Replay {
    pub until: Instant,
    pub limit: Instant,
}

impl Replay {
    pub fn start(now: Instant) -> Self {
        let limit = now + LIMIT;
        Self {
            until: (now + QUIET).min(limit),
            limit,
        }
    }

    pub fn extend(&mut self, now: Instant) -> bool {
        if now >= self.until {
            return false;
        }
        self.until = (now + QUIET).min(self.limit);
        now < self.until
    }
}

impl Pane {
    fn closed(&self) -> bool {
        self.retiring || self.eof || self.exit.is_some()
    }

    fn primary(&self) -> bool {
        !self.closed() && !self.engine.modes().alternate
    }

    fn replayable(&self) -> bool {
        self.primary() && !self.engine.synchronized()
    }

    pub fn release(&self) -> Option<Instant> {
        let synced = self.held.filter(|_| !self.released);
        let replaying = self
            .replay
            .filter(|_| self.replayable())
            .map(|replay| replay.until);
        match (synced, replaying) {
            (Some(first), Some(second)) => Some(first.min(second)),
            (first, second) => first.or(second),
        }
    }

    pub fn holding(&self) -> bool {
        let now = Instant::now();
        let synced = self.engine.synchronized() && self.held.is_none_or(|at| now < at);
        let replaying = self.primary() && self.replay.is_some_and(|replay| now < replay.until);
        synced || replaying
    }

    pub fn dirty(&self, seen: Option<&Revision>) -> bool {
        if self.holding() {
            return self
                .staged
                .as_ref()
                .is_some_and(|snapshot| seen.is_none_or(|value| *value < snapshot.revision()));
        }
        seen != Some(&self.engine.revision())
    }

    pub fn staged(
        &mut self,
        id: Id,
        telemetry: &mut wire::Telemetry,
    ) -> Result<(Revision, Arc<[u8]>), Failure> {
        let Some(snapshot) = self.staged.as_ref() else {
            return self.frame(id, None, telemetry);
        };
        let started = Instant::now();
        let state = self.screen(snapshot);
        let revision = state.revision;
        telemetry
            .terminal
            .snapshot
            .record(super::super::metrics::micros(started.elapsed()));
        let started = Instant::now();
        let encoded: Arc<[u8]> = Arc::from(wire::encode(
            &Message::Screen { pane: id, state },
            wire::FRAME,
        )?);
        telemetry
            .ipc
            .frame
            .record(super::super::metrics::micros(started.elapsed()));
        Ok((revision, encoded))
    }

    pub(in crate::host) fn defer(&mut self, now: Instant, clears: u64, synchronized: bool) {
        if synchronized || self.engine.synchronized() {
            self.synced = true;
            self.replay = None;
            return;
        }
        if !self.primary() {
            self.replay = None;
            return;
        }
        if let Some(replay) = &mut self.replay {
            if !replay.extend(now) {
                self.replay = None;
            }
            return;
        }
        if clears > 0 && self.eligible(now) {
            self.replay = Some(Replay::start(now));
        }
    }

    fn eligible(&self, now: Instant) -> bool {
        !self.synced
            && self
                .resized
                .is_some_and(|at| now.saturating_duration_since(at) <= WINDOW)
    }

    pub(in crate::host) fn reconcile(&mut self, now: Instant) {
        let expired = self.replay.is_some_and(|replay| now >= replay.until);
        if expired || !self.replayable() {
            self.replay = None;
        }
        if !self.holding()
            && self
                .resized
                .is_some_and(|at| now.saturating_duration_since(at) > WINDOW)
        {
            self.staged = None;
        }
    }
}
