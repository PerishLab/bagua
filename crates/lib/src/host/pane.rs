mod replay;
#[cfg(test)]
mod tests;

use protocol::{
    Failure,
    wire::{self, Fault, Message, Patch, Screen, Span},
};
use std::{collections::VecDeque, sync::Arc, time::Instant};
use terminal::{Engine, Extent, Point, Revision, Snapshot};
use workspace::Id;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Input,
    Reply,
}

pub(super) struct Baseline {
    pub revision: Revision,
    pub extent: Extent,
    pub alternate: bool,
    pub links: Vec<String>,
}

impl Baseline {
    fn compatible(&self, snapshot: &Snapshot) -> bool {
        if self.revision >= snapshot.revision() || self.extent != snapshot.extent() {
            return false;
        }
        self.alternate == snapshot.modes().alternate && self.links == snapshot.links()
    }
}

pub(super) struct Cached {
    pub revision: Revision,
    pub base: Option<Revision>,
    pub patch: Option<Arc<[u8]>>,
    pub screen: Option<Arc<[u8]>>,
}

impl Cached {
    fn matching(&self, seen: Option<Revision>) -> Option<&Arc<[u8]>> {
        seen.filter(|value| self.base == Some(*value))?;
        self.patch.as_ref()
    }
}

pub(super) struct Write {
    pub actor: Id,
    pub request: u64,
    pub bytes: Vec<u8>,
    pub offset: usize,
}

pub(super) struct Pane {
    pub engine: Engine,
    pub process: Option<crate::keeper::Runner>,
    pub input: VecDeque<Write>,
    pub writing: Option<Source>,
    pub replies: VecDeque<u8>,
    pub eof: bool,
    pub exit: Option<pty::Exit>,
    pub fault: Option<Fault>,
    pub cleanup: Option<Fault>,
    pub bytes: u64,
    pub encoded: u64,
    pub unsupported: u64,
    pub bells: u64,
    pub held: Option<Instant>,
    pub released: bool,
    pub replay: Option<replay::Replay>,
    pub wiped: Option<Instant>,
    pub synced: bool,
    pub aligned: bool,
    pub stale: bool,
    pub tracked: Revision,
    pub retiring: bool,
    pub reported: bool,
    pub baseline: Option<Baseline>,
    pub cached: Option<Cached>,
    pub staged: Option<Snapshot>,
    pub resized: Option<Instant>,
    pub burst: Option<super::metrics::Burst>,
    pub trace: Option<super::metrics::Trace>,
}

impl Pane {
    pub fn new(extent: Extent, history: crate::config::History) -> Result<Self, Failure> {
        let engine =
            Engine::bounded(extent, history.lines, history.bytes).map_err(|_| Failure::Payload)?;
        let tracked = engine.revision();
        Ok(Self {
            engine,
            process: None,
            input: VecDeque::new(),
            writing: None,
            replies: VecDeque::new(),
            eof: false,
            exit: None,
            fault: None,
            cleanup: None,
            bytes: 0,
            encoded: 0,
            unsupported: 0,
            bells: 0,
            held: None,
            released: false,
            replay: None,
            wiped: None,
            synced: false,
            aligned: true,
            stale: false,
            tracked,
            retiring: false,
            reported: false,
            baseline: None,
            cached: None,
            staged: None,
            resized: None,
            burst: None,
            trace: None,
        })
    }

    pub fn reset(&mut self) {
        self.baseline = None;
        self.cached = None;
    }

    pub fn prepare(&mut self, id: Id, telemetry: &mut wire::Telemetry) -> Result<(), Failure> {
        let now = self.engine.revision();
        if self
            .cached
            .as_ref()
            .is_some_and(|item| item.revision == now)
        {
            return Ok(());
        }
        let started = Instant::now();
        let snapshot = self.engine.frame();
        let patch = self.delta(&snapshot);
        let full = patch.is_none().then(|| self.screen(&snapshot));
        telemetry
            .terminal
            .snapshot
            .record(super::metrics::micros(started.elapsed()));
        let started = Instant::now();
        let (base, patch) = match patch {
            Some(state) => {
                let base = state.base;
                let encoded = wire::encode(&Message::Patch { pane: id, state }, wire::FRAME)?;
                (Some(base), Some(Arc::from(encoded)))
            }
            None => (None, None),
        };
        let screen = match full {
            Some(state) => {
                let encoded = wire::encode(&Message::Screen { pane: id, state }, wire::FRAME)?;
                Some(Arc::from(encoded))
            }
            None => None,
        };
        telemetry
            .ipc
            .frame
            .record(super::metrics::micros(started.elapsed()));
        self.engine.settle();
        self.baseline = Some(Baseline {
            revision: now,
            extent: snapshot.extent(),
            alternate: snapshot.modes().alternate,
            links: snapshot.links(),
        });
        self.cached = Some(Cached {
            revision: now,
            base,
            patch,
            screen,
        });
        Ok(())
    }

    pub fn frame(
        &mut self,
        id: Id,
        seen: Option<Revision>,
        telemetry: &mut wire::Telemetry,
    ) -> Result<(Revision, Arc<[u8]>), Failure> {
        self.sync();
        self.prepare(id, telemetry)?;
        let revision = self.engine.revision();
        if let Some(patch) = self.cached.as_ref().and_then(|item| item.matching(seen)) {
            return Ok((revision, Arc::clone(patch)));
        }
        if let Some(screen) = self.cached.as_ref().and_then(|item| item.screen.as_ref()) {
            return Ok((revision, Arc::clone(screen)));
        }
        let started = Instant::now();
        let state = self.screen(&self.engine.frame());
        telemetry
            .terminal
            .snapshot
            .record(super::metrics::micros(started.elapsed()));
        let started = Instant::now();
        let encoded: Arc<[u8]> = Arc::from(wire::encode(
            &Message::Screen { pane: id, state },
            wire::FRAME,
        )?);
        telemetry
            .ipc
            .frame
            .record(super::metrics::micros(started.elapsed()));
        if let Some(cached) = &mut self.cached {
            cached.screen = Some(Arc::clone(&encoded));
        }
        Ok((revision, encoded))
    }

    pub(super) fn screen(&self, snapshot: &Snapshot) -> Screen {
        let mut state = Screen::from(snapshot);
        state.bytes = self.bytes;
        state.unsupported = self.unsupported;
        state.bells = self.bells;
        state
    }

    fn delta(&self, snapshot: &Snapshot) -> Option<Patch> {
        let base = self.baseline.as_ref()?;
        if !base.compatible(snapshot) {
            return None;
        }
        let extent = snapshot.extent();
        let modes = snapshot.modes();
        let limit = (usize::from(extent.width()) * usize::from(extent.height())) / 2;
        let mut total = 0usize;
        let mut dirty = Vec::new();
        for y in 0..extent.height() {
            let Some((left, right)) = self.engine.dirty(y) else {
                continue;
            };
            if left >= right {
                continue;
            }
            total += usize::from(right - left);
            if total > limit {
                return None;
            }
            dirty.push((y, left, right));
        }
        let rows = dirty
            .into_iter()
            .map(|(y, left, right)| Span {
                row: y,
                start: left,
                cells: (left..right)
                    .map(|x| snapshot.cell(Point { x, y }).unwrap())
                    .collect(),
            })
            .collect();
        Some(Patch {
            bytes: self.bytes,
            unsupported: self.unsupported,
            bells: self.bells,
            base: base.revision,
            revision: snapshot.revision(),
            extent,
            cursor: snapshot.cursor(),
            modes,
            wrapped: (0..extent.height())
                .map(|row| snapshot.wrapped(row))
                .collect(),
            rows,
        })
    }

    pub fn receiving(&self) -> bool {
        !self.eof && !self.retiring && self.replies.len() <= 65_536
    }

    pub fn facts(&self) -> [bool; 5] {
        [
            self.eof,
            self.exit.is_some(),
            self.process.is_none(),
            self.fault.is_some(),
            self.cleanup.is_some(),
        ]
    }

    pub fn changes(&self, id: Id, before: [bool; 5]) -> [Option<super::Event>; 5] {
        let after = self.facts();
        std::array::from_fn(|index| {
            if before[index] || !after[index] {
                return None;
            }
            Some(match index {
                0 => super::Event::Eof(id),
                1 => super::Event::Exit(id, self.exit.unwrap()),
                2 => super::Event::Release(id),
                3 => super::Event::Fault(id),
                _ => super::Event::Cleanup(id),
            })
        })
    }

    pub fn finished(&self) -> bool {
        match self {
            Self {
                exit: Some(_),
                eof: true,
                process: None,
                retiring: false,
                fault: None,
                cleanup: None,
                ..
            } => self.input.is_empty() && self.replies.is_empty(),
            _ => false,
        }
    }

    pub fn pending(&self, actor: Id) -> bool {
        self.input.iter().any(|write| write.actor == actor)
    }

    pub fn queued(&self) -> usize {
        self.input.iter().map(|write| write.bytes.len()).sum()
    }
}
