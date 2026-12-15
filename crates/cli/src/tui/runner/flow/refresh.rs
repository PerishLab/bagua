use super::super::Runner;
use crate::error::Error;
use client::{App, Terminal};
use protocol::{Failure, wire::Message};
use std::time::{Duration, Instant};
use terminal::Revision;
use workspace::Id;

pub(in crate::tui::runner) const FRAME: Duration = Duration::from_millis(16);
pub(in crate::tui::runner) const SETTLE: Duration = Duration::from_millis(40);
pub(in crate::tui::runner) const VERTICAL: Duration = Duration::from_millis(55);
const PRIORITY: Duration = Duration::from_millis(120);

pub(in crate::tui::runner) fn settle(vertical: bool) -> Duration {
    if vertical { VERTICAL } else { SETTLE }
}

#[derive(Clone, Copy)]
pub(in crate::tui::runner) struct Resize {
    pub(in crate::tui::runner) at: Instant,
    immediate: bool,
}

impl Resize {
    pub(in crate::tui::runner) fn change(
        now: Instant,
        vertical: bool,
        previous: Option<Self>,
    ) -> Self {
        let immediate =
            vertical && previous.is_none_or(|last| now.duration_since(last.at) >= SETTLE);
        Self { at: now, immediate }
    }
}

pub(in crate::tui::runner) struct Presentation {
    at: Instant,
    size: (u16, u16),
    priority: Option<Priority>,
}

struct Priority {
    pane: Id,
    until: Instant,
    revision: Option<Revision>,
}

impl Priority {
    fn update(&self, app: &App, message: &Message) -> Option<Revision> {
        let revision = match message {
            Message::Screen { pane, state } if *pane == self.pane => state.revision,
            Message::Patch { pane, state } if *pane == self.pane => {
                let current = app.screen(*pane)?;
                let software = !state.cursor.visible && !state.rows.is_empty();
                let cursor = current.cursor != state.cursor
                    || state
                        .rows
                        .iter()
                        .any(|span| span.row == state.cursor.position.y);
                if self.revision.is_none() && !software && !cursor {
                    return None;
                }
                state.revision
            }
            _ => return None,
        };
        (screen(app, self.pane) < Some(revision)).then_some(revision)
    }

    fn visible(&self, app: &App) -> bool {
        self.revision.is_some()
            && app.focus() == Some(self.pane)
            && screen(app, self.pane) == self.revision
    }
}

fn screen(app: &App, pane: Id) -> Option<Revision> {
    app.screen(pane).map(|screen| screen.revision)
}

impl Presentation {
    pub(in crate::tui::runner) fn new(at: Instant) -> Self {
        Self {
            at,
            size: (0, 0),
            priority: None,
        }
    }

    pub(in crate::tui::runner) fn input(&mut self, pane: Id, now: Instant) {
        let until = now + PRIORITY;
        match &mut self.priority {
            Some(slot) if slot.pane == pane && now < slot.until => slot.until = until,
            slot => {
                *slot = Some(Priority {
                    pane,
                    until,
                    revision: None,
                });
            }
        }
    }

    pub(in crate::tui::runner) fn cancel(&mut self) {
        self.priority = None;
    }

    pub(in crate::tui::runner) fn accept(
        &mut self,
        app: &mut App,
        message: Message,
        now: Instant,
    ) -> Result<(), Failure> {
        let Some(slot) = self.priority.as_mut().filter(|slot| now < slot.until) else {
            self.cancel();
            return app.accept(message);
        };
        let update = slot.update(app, &message);
        app.accept(message)?;
        if app.focus() != Some(slot.pane) || !app.controller() {
            self.cancel();
        } else if let Some(revision) = update
            && screen(app, slot.pane) == Some(revision)
        {
            slot.revision = Some(revision);
        }
        Ok(())
    }

    pub(in crate::tui::runner) fn paint(&mut self, app: &App, size: (u16, u16), now: Instant) {
        let slot = self.priority.as_mut();
        if let Some(slot) = slot.filter(|slot| now < slot.until && slot.visible(app)) {
            slot.revision = None;
        }
        self.at = now;
        self.size = size;
    }

    fn advance(&self, app: &App, now: Instant) -> Option<Duration> {
        let slot = self.priority.as_ref()?;
        (now < slot.until && slot.visible(app)).then_some(Duration::ZERO)
    }

    pub(in crate::tui::runner) fn prioritized(&self, app: &App, now: Instant) -> bool {
        self.advance(app, now).is_some()
    }

    pub(in crate::tui::runner) fn delay(
        &self,
        app: &App,
        now: Instant,
        size: (u16, u16),
        resize: Option<Resize>,
    ) -> Duration {
        let vertical = size.0 == self.size.0 && size.1 != self.size.1;
        let immediate = resize.is_some_and(|resize| resize.immediate && self.at < resize.at);
        if vertical && immediate {
            return Duration::ZERO;
        }
        let regular = (self.at + FRAME).saturating_duration_since(now);
        self.advance(app, now)
            .map_or(regular, |early| early.min(regular))
    }
}

impl Runner {
    pub(in crate::tui::runner) fn paint(&mut self, terminal: &mut Terminal) -> Result<(), Error> {
        let now = Instant::now();
        if self.app.dirty() && !self.suspended && self.cadence(now).is_zero() {
            let paint = self.app.paint()?;
            let compose = super::latency::micros(now.elapsed());
            terminal.present(paint)?;
            self.counts[2] = self.counts[2].saturating_add(u64::from(self.app.projecting()));
            self.app.clean();
            self.presentation.paint(&self.app, self.size, now);
            self.latency.painted(compose, now);
        }
        Ok(())
    }

    pub(in crate::tui::runner) fn cadence(&self, now: Instant) -> Duration {
        let resize = self
            .resized
            .filter(|_| cfg!(all(target_os = "windows", target_arch = "x86_64")));
        self.presentation.delay(&self.app, now, self.size, resize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::wire::{Patch, Screen};
    use terminal::{Engine, Extent};
    use workspace::{Entry, Geometry, Operation, World};
    #[test]
    fn echo() {
        let size = (80, 24);
        let actor = Id::new(100).unwrap();
        let extent = Extent::new(size.0, size.1).unwrap();
        let mut world = World::default();
        let entry = Entry {
            name: "workspace".into(),
            viewport: Geometry::new(size.0, size.1).unwrap(),
            create: true,
            observe: false,
            fixed: false,
        };
        world.apply(actor, Operation::Enter(entry)).unwrap();
        let mut app = App::new(actor, Id::new(1).unwrap(), extent);
        app.catalog(world.snapshot()).unwrap();
        let state = Screen::from(&Engine::new(extent, 64).unwrap().snapshot());
        let pane = app.focus().unwrap();
        let mut patch = Patch {
            bytes: 1,
            unsupported: 0,
            bells: 0,
            base: state.revision,
            revision: Revision::new(1),
            extent,
            cursor: state.cursor,
            modes: state.modes,
            wrapped: state.wrapped.clone(),
            rows: Vec::new(),
        };
        app.accept(Message::Screen { pane, state }).unwrap();
        let start = Instant::now();
        let time = |millis| start + Duration::from_millis(millis);
        let mut paint = Presentation::new(start);
        let mut update = |paint: &mut Presentation, app: &mut App, millis, revision| {
            patch.cursor.position.x += 1;
            let state = patch.clone();
            patch.base = patch.revision;
            patch.revision = Revision::new(revision);
            paint
                .accept(app, Message::Patch { pane, state }, time(millis))
                .unwrap();
        };
        let delay = |paint: &Presentation, app: &App, millis| {
            paint.delay(app, time(millis), size, None).as_millis()
        };
        paint.input(pane, time(1));
        for (arrival, revision) in [(2, 2), (4, 3)] {
            update(&mut paint, &mut app, arrival, revision);
            assert_eq!(delay(&paint, &app, arrival), 0);
            paint.paint(&app, size, time(arrival));
            assert_eq!(delay(&paint, &app, arrival), 16);
        }
        paint.input(pane, time(19));
        paint.input(pane, time(45));
        paint.paint(&app, size, time(50));
        update(&mut paint, &mut app, 51, 4);
        assert_eq!(delay(&paint, &app, 51), 0);
        paint.paint(&app, size, time(51));
        paint.paint(&app, size, time(67));
        update(&mut paint, &mut app, 77, 5);
        assert_eq!(delay(&paint, &app, 77), 0);
        paint.paint(&app, size, time(77));
        paint.paint(&app, size, time(155));
        update(&mut paint, &mut app, 165, 6);
        assert_eq!(delay(&paint, &app, 165), 6);
        paint.input(pane, time(166));
        update(&mut paint, &mut app, 166, 7);
        assert_eq!(delay(&paint, &app, 166), 0);
        paint.cancel();
        assert_eq!(delay(&paint, &app, 166), 5);
        patch.cursor.visible = false;
        let mut hidden = app.screen(pane).unwrap().clone();
        hidden.cursor.visible = false;
        hidden.revision = patch.base;
        app.accept(Message::Screen {
            pane,
            state: hidden,
        })
        .unwrap();
        patch.rows = vec![protocol::wire::Span {
            row: 10,
            start: 0,
            cells: vec![terminal::Cell::default()],
        }];
        paint.input(pane, time(175));
        paint
            .accept(
                &mut app,
                Message::Patch {
                    pane,
                    state: patch.clone(),
                },
                time(176),
            )
            .unwrap();
        assert_eq!(delay(&paint, &app, 176), 0);
        paint.paint(&app, size, time(176));
        let mut next = patch;
        next.base = next.revision;
        next.revision = Revision::new(8);
        next.rows.clear();
        app.clean();
        paint
            .accept(&mut app, Message::Patch { pane, state: next }, time(177))
            .unwrap();
        assert!(!app.dirty());
        assert_eq!(delay(&paint, &app, 177), 15);
    }

    #[test]
    fn vertical() {
        assert_eq!(settle(true), Duration::from_millis(55));
        assert_eq!(settle(false), Duration::from_millis(40));
        let start = Instant::now();
        let time = |millis| start + Duration::from_millis(millis);
        let mut paint = Presentation::new(start);
        let id = Id::new(1).unwrap();
        let app = App::new(id, id, terminal::Extent::new(56, 49).unwrap());
        let delay = |paint: &Presentation, millis, size, resize| {
            paint.delay(&app, time(millis), size, resize).as_millis()
        };
        paint.paint(&app, (56, 49), start);
        let first = Resize::change(time(4), true, None);
        assert_eq!(delay(&paint, 4, (56, 47), Some(first)), 0);
        assert_eq!(delay(&paint, 4, (58, 47), Some(first)), 12);
        paint.paint(&app, (56, 47), time(4));
        assert_eq!(delay(&paint, 6, (56, 47), Some(first)), 14);
        let second = Resize::change(time(6), true, Some(first));
        assert_eq!(delay(&paint, 6, (56, 45), Some(second)), 14);
        assert_eq!(delay(&paint, 20, (56, 45), Some(second)), 0);
        paint.paint(&app, (56, 45), time(47));
        let next = Resize::change(time(48), true, Some(second));
        assert_eq!(delay(&paint, 48, (56, 49), Some(next)), 0);
    }
}
