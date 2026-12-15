mod trace;
use super::Host;
use protocol::wire::{Client, Echo, Slow, Telemetry, Transition};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use terminal::Extent;
pub(super) use trace::{Change, Trace};
use workspace::Id;

const TRANSITIONS: usize = 16;
const SLOW: usize = 16;
const WINDOW: Duration = Duration::from_millis(2_000);
const EXPIRY: Duration = Duration::from_secs(2);
const IDLE: Duration = Duration::from_millis(500);
const QUIET: Duration = Duration::from_millis(250);

pub(super) fn micros(elapsed: Duration) -> u64 {
    elapsed.as_micros().try_into().unwrap_or(u64::MAX)
}

fn millis(elapsed: Duration) -> u64 {
    elapsed.as_millis().try_into().unwrap_or(u64::MAX)
}

#[derive(Default)]
pub(super) struct Tracker {
    sequence: u64,
    transitions: VecDeque<Transition>,
    echo: Echo,
    slow: VecDeque<Slow>,
    inputs: VecDeque<protocol::wire::Trace>,
}

fn retain<T>(items: &mut VecDeque<T>, item: T, pane: impl Fn(&T) -> u64) {
    if items.len() >= SLOW {
        let mut counts = std::collections::BTreeMap::new();
        for sample in items.iter() {
            *counts.entry(pane(sample)).or_insert(0usize) += 1;
        }
        let most = counts.values().max().copied().unwrap_or_default();
        if let Some(index) = items
            .iter()
            .position(|sample| counts[&pane(sample)] == most)
        {
            items.remove(index);
        }
    }
    items.push_back(item);
}

impl Tracker {
    pub fn open(
        &mut self,
        id: Id,
        gap: u64,
        state: ((Extent, u16, bool), (Extent, u16)),
    ) -> Transition {
        let ((before, prior, alternate), (after, current)) = state;
        self.sequence = self.sequence.saturating_add(1);
        let record = Transition {
            sequence: self.sequence,
            pane: id.value(),
            gap,
            width: (before.width(), after.width()),
            height: (before.height(), after.height()),
            cursor: (prior, current, current),
            shifted: prior.saturating_sub(current),
            alternate,
            ..Transition::default()
        };
        if self.transitions.len() >= TRANSITIONS {
            self.transitions.pop_front();
        }
        self.transitions.push_back(record);
        record
    }

    pub fn sync(&mut self, record: Transition) {
        if let Some(slot) = self
            .transitions
            .iter_mut()
            .rev()
            .find(|item| item.sequence == record.sequence)
        {
            *slot = record;
        }
    }

    pub fn snapshot(&self) -> Vec<Transition> {
        self.transitions.iter().copied().collect()
    }

    pub fn observe(&mut self, report: Client) {
        self.echo.merge(report.echo);
        for item in report.slow {
            retain(&mut self.slow, item, |sample| sample.pane);
        }
    }

    pub fn echo(&self) -> Option<Client> {
        if self.echo.total.samples == 0 && self.slow.is_empty() {
            return None;
        }
        Some(Client {
            echo: self.echo,
            slow: self.slow.iter().copied().collect(),
        })
    }
}

pub(super) struct Burst {
    started: Instant,
    updated: Option<Instant>,
    pub closed: bool,
    pub record: Transition,
}

impl Burst {
    pub fn new(now: Instant, record: Transition) -> Self {
        Self {
            started: now,
            updated: None,
            closed: false,
            record,
        }
    }

    pub fn active(&self, now: Instant) -> bool {
        if self.closed {
            return false;
        }
        let elapsed = now.saturating_duration_since(self.started);
        if elapsed > WINDOW {
            return false;
        }
        match self.updated {
            Some(last) => now.saturating_duration_since(last) <= QUIET,
            None => elapsed <= IDLE,
        }
    }

    pub fn absorb(&mut self, now: Instant, state: (u64, u16), counts: [u64; 3]) {
        let (bytes, cursor) = state;
        let elapsed = millis(now.saturating_duration_since(self.started));
        if self.record.reads == 0 {
            self.record.delay = elapsed;
        }
        self.record.span = elapsed;
        self.record.reads = self.record.reads.saturating_add(1);
        self.record.bytes = self.record.bytes.saturating_add(bytes);
        self.record.cursor.2 = cursor;
        self.record.scrolled = self.record.scrolled.saturating_add(counts[0]);
        self.record.clears = self.record.clears.saturating_add(counts[1]);
        self.record.rewinds = self.record.rewinds.saturating_add(counts[2]);
        self.updated = Some(now);
    }

    pub fn frame(&mut self) {
        self.record.frames = self.record.frames.saturating_add(1);
    }
}

impl Host {
    pub fn telemetry(&self) -> Telemetry {
        self.telemetry
    }

    pub(crate) fn measurements(&mut self) -> &mut Telemetry {
        &mut self.telemetry
    }

    pub fn transitions(&self) -> Vec<Transition> {
        self.tracker.snapshot()
    }

    pub fn echo(&self) -> Option<Client> {
        self.tracker.echo()
    }

    pub(super) fn observed(&mut self, report: Client) {
        self.tracker.observe(report);
    }

    pub(super) fn status(
        &mut self,
        actor: Id,
        request: u64,
        extended: bool,
    ) -> Result<(), protocol::Failure> {
        let mut state = protocol::wire::Diagnostics {
            profiles: Vec::new(),
            inputs: Vec::new(),
            instance: self.instance,
            clients: self.clients.len() as u32,
            sessions: self.world.snapshot().sessions().count() as u32,
            panes: self.panes.len() as u32,
            draining: self.draining,
            isolated: self.isolated,
            telemetry: Some(Box::new(self.telemetry())),
            transitions: self.transitions(),
            echo: self.echo().map(Box::new),
            orphans: self.orphans().len() as u32,
        };
        self.reply(actor, request, Ok(protocol::Status::Admitted))?;
        if extended {
            state.profiles = self
                .panes
                .iter()
                .map(|(id, pane)| pane.summary(*id))
                .collect();
            state.inputs = self.tracker.inputs.iter().copied().collect();
        }
        self.deliver(actor, protocol::wire::Message::Status { request, state })?;
        self.complete(actor, request, Ok(()))
    }

    pub(super) fn record(
        &mut self,
        actor: Id,
        request: u64,
        report: Client,
    ) -> Result<(), protocol::Failure> {
        report.check()?;
        self.observed(report);
        self.reply(actor, request, Ok(protocol::Status::Admitted))?;
        self.complete(actor, request, Ok(()))
    }

    pub(super) fn resized(&mut self, id: Id, before: (Extent, u16, bool), after: (Extent, u16)) {
        let now = Instant::now();
        self.telemetry.terminal.resizes = self.telemetry.terminal.resizes.saturating_add(1);
        if before.0.width() == after.0.width() {
            self.telemetry.terminal.vertical = self.telemetry.terminal.vertical.saturating_add(1);
        }
        let Some(pane) = self.panes.get_mut(&id) else {
            return;
        };
        if let Some(prior) = pane.burst.take() {
            self.tracker.sync(prior.record);
        }
        let gap = pane
            .resized
            .map_or(0, |prior| millis(now.saturating_duration_since(prior)));
        pane.resized = Some(now);
        pane.silence();
        pane.synced = false;
        let record = self.tracker.open(id, gap, (before, after));
        pane.burst = Some(Burst::new(now, record));
    }

    pub(super) fn framed(&mut self, id: Id, actor: Id, change: Option<Change>) {
        let now = Instant::now();
        let Some(pane) = self.panes.get_mut(&id) else {
            return;
        };
        pane.profile.published = pane.profile.published.saturating_add(1);
        if let Some(change) = change
            && let Some(mut sample) = pane.published(actor, now, &mut self.telemetry.pty, change)
        {
            sample.pane = id.value();
            retain(&mut self.tracker.inputs, sample, |sample| sample.pane);
        }
        let Some(burst) = &mut pane.burst else {
            return;
        };
        if burst.active(now) {
            burst.frame();
            self.tracker.sync(burst.record);
        } else {
            self.tracker.sync(burst.record);
            pane.burst = None;
        }
    }

    pub(crate) fn waited(&mut self, handles: usize, idle: bool) {
        let state = &mut self.telemetry.host;
        state.handles = state.handles.max(handles as u64);
        state.idle = state.idle.saturating_add(u64::from(idle));
    }
}

impl super::pane::Pane {
    pub(super) fn record(&mut self, now: Instant, bytes: u64, counts: [u64; 3]) {
        let cursor = self.engine.position().y;
        let Some(burst) = &mut self.burst else {
            return;
        };
        if burst.active(now) {
            burst.absorb(now, (bytes, cursor), counts);
        } else {
            burst.closed = true;
        }
    }
}

#[cfg(test)]
mod tests;
