use super::Pane;
use protocol::{
    Failure,
    wire::{self, Message},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use terminal::{Extent, Revision};
use workspace::Id;

const WINDOW: Duration = Duration::from_millis(500);
const QUIET: Duration = Duration::from_millis(45);
const BURST: Duration = Duration::from_millis(200);
const LIMIT: Duration = Duration::from_millis(2500);

fn pause(scrolling: bool) -> Duration {
    if scrolling { BURST } else { QUIET }
}

#[derive(Clone, Copy)]
pub(in crate::host) struct Replay {
    pub until: Instant,
    pub limit: Instant,
    pub scrolling: bool,
}

impl Replay {
    pub fn start(now: Instant, limit: Instant, scrolling: bool) -> Self {
        Self {
            until: (now + pause(scrolling)).min(limit),
            limit,
            scrolling,
        }
    }

    pub fn extend(&mut self, now: Instant, scrolling: bool) -> bool {
        if now >= self.until {
            return false;
        }
        self.scrolling |= scrolling;
        self.until = (now + pause(self.scrolling)).min(self.limit);
        now < self.until
    }
}

impl Pane {
    fn closed(&self) -> bool {
        self.retiring || self.eof || self.exit.is_some()
    }

    pub(in crate::host) fn primary(&self) -> bool {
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

    pub(in crate::host) fn silence(&mut self) {
        self.accrue(Instant::now());
        self.clear();
    }

    fn clear(&mut self) {
        self.replay = None;
        self.wiped = None;
    }

    pub(in crate::host) fn diverge(&mut self, extent: Extent) {
        self.stale |= self.engine.extent() != extent;
    }

    pub(in crate::host) fn refresh(&mut self) -> Result<(), Failure> {
        if !std::mem::replace(&mut self.stale, false) {
            return Ok(());
        }
        self.tracked = self.engine.touch().map_err(|_| Failure::Payload)?;
        self.reset();
        Ok(())
    }

    pub(in crate::host) fn resize(&mut self, extent: Extent) -> Option<wire::Fault> {
        let size = pty::Size::new(extent.width(), extent.height())?;
        let error = self.process.as_mut()?.resize(size).err()?;
        self.fault = Some(error.clone());
        self.reported = false;
        Some(error)
    }

    pub(super) fn sync(&mut self) {
        if self.holding() {
            return;
        }
        let changed = self
            .staged
            .as_ref()
            .is_none_or(|snapshot| snapshot.revision() != self.engine.revision());
        if self.wiped.is_some() {
            if changed {
                self.staged = Some(self.engine.frame());
            }
        } else if self.staged.is_some() && changed {
            self.staged = None;
        }
    }

    pub(in crate::host) fn defer(&mut self, now: Instant, activity: [u64; 2], synchronized: bool) {
        let [clears, scrolled] = activity;
        if synchronized || self.engine.synchronized() {
            self.synced = true;
            self.clear();
            return;
        }
        if !self.primary() {
            self.clear();
            return;
        }
        if self.wiped.is_some_and(|limit| now >= limit) {
            self.wiped = None;
        }
        let scrolling = scrolled > 0;
        if let Some(replay) = &mut self.replay {
            if replay.extend(now, scrolling) {
                return;
            }
            self.replay = None;
        }
        if let Some(limit) = self.wiped {
            if clears > 0 || scrolling {
                self.replay = Some(Replay::start(now, limit, scrolling));
            }
            return;
        }
        if clears > 0 && self.eligible(now) {
            let limit = now + LIMIT;
            self.wiped = Some(limit);
            self.replay = Some(Replay::start(now, limit, scrolling));
        }
    }

    fn eligible(&self, now: Instant) -> bool {
        !self.synced
            && self
                .resized
                .is_some_and(|at| now.saturating_duration_since(at) <= WINDOW)
    }

    pub(in crate::host) fn reconcile(&mut self, now: Instant) {
        self.accrue(now);
        let expired = self.replay.is_some_and(|replay| now >= replay.until);
        if expired || !self.replayable() {
            self.replay = None;
        }
        if !self.replayable() || self.wiped.is_some_and(|limit| now >= limit) {
            self.wiped = None;
        }
        if !self.holding()
            && self.wiped.is_none()
            && self
                .resized
                .is_some_and(|at| now.saturating_duration_since(at) > WINDOW)
        {
            self.staged = None;
        }
    }
}
