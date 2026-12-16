use super::{EXPIRY, micros};
use crate::host::pane::{Baseline, Pane};
use protocol::wire;
use std::time::{Duration, Instant};
use workspace::Id;

#[derive(Clone, Copy)]
pub(in crate::host) enum Change {
    Screen(u16),
    Patch(u16, bool),
}

impl Change {
    pub fn new(base: Option<&Baseline>, patch: Option<&wire::Patch>) -> Self {
        match (base, patch) {
            (Some(base), Some(patch)) => Self::Patch(
                patch.rows.len() as u16,
                base.cursor != patch.cursor.position,
            ),
            _ => Self::Patch(0, false),
        }
    }
}

enum Stage {
    Admitted(u64),
    Written,
    Ingested(Instant),
}

pub(in crate::host) struct Trace {
    actor: Id,
    start: Instant,
    stage: Stage,
    written: Instant,
    checked: Instant,
    held: Duration,
    sample: wire::Trace,
}

impl Pane {
    pub(in crate::host) fn summary(&self, id: Id) -> wire::Profile {
        wire::Profile {
            pane: id.value(),
            alternate: self.engine.modes().alternate,
            synchronized: self.engine.synchronized(),
            ..self.profile
        }
    }

    pub(in crate::host) fn admitted(&mut self, key: (Id, u64), now: Instant) {
        if self.active(now).is_none() {
            self.trace = Some(Trace {
                actor: key.0,
                start: now,
                stage: Stage::Admitted(key.1),
                written: now,
                checked: now,
                held: Duration::ZERO,
                sample: wire::Trace::default(),
            });
        }
    }

    fn active(&mut self, now: Instant) -> Option<&mut Trace> {
        if now.saturating_duration_since(self.trace.as_ref()?.start) >= EXPIRY {
            self.trace = None;
        }
        self.trace.as_mut()
    }

    pub(in crate::host) fn written(
        &mut self,
        key: (Id, u64),
        now: Instant,
        metrics: &mut wire::Pty,
    ) {
        let Some(trace) = self.active(now) else {
            return;
        };
        if let Stage::Admitted(request) = trace.stage
            && (trace.actor, request) == key
        {
            let elapsed = micros(now.saturating_duration_since(trace.start));
            trace.sample.write = elapsed;
            trace.written = now;
            trace.stage = Stage::Written;
            metrics.write.record(elapsed);
            self.profile.write.record(elapsed);
        }
    }

    pub(in crate::host) fn failed(&mut self, key: (Id, u64)) {
        if let Some(trace) = &self.trace
            && let Stage::Admitted(request) = trace.stage
            && (trace.actor, request) == key
        {
            self.trace = None;
        }
    }

    pub(in crate::host) fn accrue(&mut self, now: Instant) {
        if self.trace.is_none() {
            return;
        }
        let sync = self
            .engine
            .synchronized()
            .then_some(self.held.unwrap_or(now));
        let replay = self
            .replay
            .filter(|_| self.primary())
            .map(|item| item.until);
        let Some(trace) = &mut self.trace else { return };
        if let Some(end) = sync.max(replay) {
            trace.held += end.min(now).saturating_duration_since(trace.checked);
        }
        trace.checked = now;
    }

    pub(in crate::host) fn synchronize(&mut self, now: Instant) {
        let observed = std::mem::take(&mut self.observed);
        if !self.engine.synchronized() {
            if observed || (self.held.is_some() && !self.released) {
                self.streak = 0;
            }
            self.held = None;
            self.released = false;
            return;
        }
        if self.released {
            return;
        }
        if self.held.is_none() {
            let budget = match self.streak {
                0 => 16,
                1 => 4,
                2 => 1,
                _ => 0,
            };
            self.held = Some(now + Duration::from_millis(budget));
            if budget == 0 {
                self.released = true;
                return;
            }
            self.profile.holds = self.profile.holds.saturating_add(1);
        } else if self.held.is_some_and(|at| now >= at) {
            self.profile.timeouts = self.profile.timeouts.saturating_add(1);
            self.streak = self.streak.saturating_add(1);
            self.released = true;
        }
    }

    pub(in crate::host) fn responded(&mut self, now: Instant, count: u64, metrics: &mut wire::Pty) {
        self.profile.reads = self.profile.reads.saturating_add(1);
        self.profile.rx = self.profile.rx.saturating_add(count);
        let Some(trace) = self.active(now) else {
            return;
        };
        if matches!(trace.stage, Stage::Admitted(_)) {
            return;
        }
        trace.sample.reads += 1;
        trace.sample.bytes += count;
        if matches!(trace.stage, Stage::Written) {
            let elapsed = micros(now.saturating_duration_since(trace.written));
            trace.sample.response = elapsed;
            trace.stage = Stage::Ingested(now);
            metrics.response.record(elapsed);
            self.profile.response.record(elapsed);
        }
    }

    pub(in crate::host) fn published(
        &mut self,
        actor: Id,
        now: Instant,
        metrics: &mut wire::Pty,
        change: Change,
    ) -> Option<wire::Trace> {
        self.accrue(now);
        let trace = self.active(now)?;
        let Stage::Ingested(at) = trace.stage else {
            return None;
        };
        if trace.actor != actor {
            return None;
        }
        trace.sample.frames += 1;
        if trace.sample.frames == 1 {
            let elapsed = micros(now.saturating_duration_since(at));
            metrics.publish.record(elapsed);
            self.profile.publish.record(elapsed);
        }
        let rows = match change {
            Change::Patch(0, false) => return None,
            Change::Patch(rows, _) | Change::Screen(rows) => rows,
        };
        let trace = self.trace.take()?;
        if now.saturating_duration_since(trace.start) < Duration::from_millis(20) {
            return None;
        }
        Some(wire::Trace {
            alternate: self.engine.modes().alternate,
            synchronized: self.engine.synchronized(),
            visible: micros(now.saturating_duration_since(trace.written)),
            held: micros(trace.held),
            rows,
            screen: matches!(change, Change::Screen(_)),
            ..trace.sample
        })
    }
}
