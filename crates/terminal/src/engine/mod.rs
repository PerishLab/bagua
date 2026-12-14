mod codes;
mod driver;
mod erase;
mod glyphs;
mod grid;
mod perform;

use std::sync::Arc;

pub(crate) use perform::Performer;

use crate::screen::snapshot::State;
use crate::{
    CHUNK, Cursor, Extent, Failure, History, Input, Modes, Point, Report, Revision, Snapshot,
    Style, events, profile,
};
use driver::Driver;
use grid::Grid;
use perform::Core;

pub struct Engine {
    core: Core,
    driver: Driver,
    extent: Extent,
    history: usize,
    revision: Revision,
    epoch: u64,
}

impl Engine {
    pub fn new(extent: Extent, history: usize) -> Result<Self, Failure> {
        Self::bounded(extent, history, crate::STORAGE)
    }

    pub fn bounded(extent: Extent, history: usize, bytes: usize) -> Result<Self, Failure> {
        profile::check(extent, history)?;
        Ok(Self {
            core: Core {
                primary: Grid::new(extent, true),
                alternate: Grid::new(extent, false),
                style: Style::new(),
                modes: Modes::default(),
                visible: true,
                recent: None,
                events: events::Events::new(History::new(history, bytes)?),
            },
            driver: Driver::new(),
            extent,
            history,
            revision: Revision::default(),
            epoch: 0,
        })
    }

    pub fn revision(&self) -> Revision {
        self.revision
    }

    pub fn extent(&self) -> Extent {
        self.extent
    }

    pub fn position(&self) -> Point {
        let grid = self.core.grid();
        Point {
            x: grid.cursor.x.min(self.extent.width() - 1),
            y: grid.cursor.y,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Result<Report, Failure> {
        if bytes.len() > CHUNK {
            return Err(Failure::Capacity);
        }
        if !bytes.is_empty() {
            let revision = self.revision.next().ok_or(Failure::Revision)?;
            let before = self.core.events.history.range().next;
            let mut performer = Performer {
                core: &mut self.core,
                epochs: 0,
                escaped: false,
            };
            self.driver.process(&mut performer, bytes);
            let epochs = performer.epochs;
            let after = self.core.events.history.range().next;
            self.core.events.scroll(after.saturating_sub(before));
            self.epoch = self.epoch.checked_add(epochs).ok_or(Failure::Revision)?;
            if self.core.events.synchronized {
                self.core.events.held = self.core.events.held.saturating_add(bytes.len());
                if self.core.events.held > 65_536 {
                    self.core.events.synchronize(false);
                }
            }
            self.revision = revision;
        }
        Ok(self.core.events.take(self.revision))
    }

    pub fn resize(&mut self, extent: Extent) -> Result<Revision, Failure> {
        profile::check(extent, self.history)?;
        if extent == self.extent {
            return Ok(self.revision);
        }
        let revision = self.revision.next().ok_or(Failure::Revision)?;
        let epoch = self.epoch.checked_add(1).ok_or(Failure::Revision)?;
        self.core.primary.resize(extent);
        self.core.alternate.resize(extent);
        self.extent = extent;
        self.revision = revision;
        self.epoch = epoch;
        Ok(revision)
    }

    pub fn touch(&mut self) -> Result<Revision, Failure> {
        let revision = self.revision.next().ok_or(Failure::Revision)?;
        let epoch = self.epoch.checked_add(1).ok_or(Failure::Revision)?;
        self.revision = revision;
        self.epoch = epoch;
        Ok(revision)
    }

    pub fn snapshot(&self) -> Snapshot {
        self.capture(self.core.events.history.clone())
    }

    pub fn frame(&self) -> Snapshot {
        self.capture(History::default())
    }

    fn capture(&self, history: History) -> Snapshot {
        let grid = self.core.grid();
        let width = self.extent.width();
        let cursor = Cursor {
            position: Point {
                x: grid.cursor.x.min(width - 1),
                y: grid.cursor.y,
            },
            visible: self.core.visible,
            pending: grid.cursor.x >= width,
        };
        let state = State {
            cursor,
            modes: self.modes(),
            revision: self.revision,
        };
        Snapshot::new(Arc::clone(&grid.buffer), state, history)
    }

    pub fn dirty(&self, row: u16) -> Option<(u16, u16)> {
        self.core
            .grid()
            .dirty
            .get(usize::from(row))
            .copied()
            .flatten()
    }

    pub fn settle(&mut self) {
        self.core.active().settle();
    }

    pub fn history(&self) -> &History {
        &self.core.events.history
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn trim(&mut self, bytes: usize) {
        self.core.events.history.trim(bytes);
    }

    pub fn budget(&mut self, bytes: usize) {
        self.core.events.history.budget(bytes);
    }

    pub fn modes(&self) -> Modes {
        let mut modes = self.core.modes;
        modes.keyboard = self.core.events.keyboard.flags(modes.alternate);
        modes
    }

    pub fn synchronized(&self) -> bool {
        self.core.events.synchronized
    }

    pub fn encode(&self, input: Input<'_>) -> Result<Vec<u8>, Failure> {
        input.encode(self.modes(), self.extent)
    }
}
