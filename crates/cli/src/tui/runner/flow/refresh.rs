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
const PRIORITY: Duration = FRAME.saturating_mul(2);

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
    early: Option<Instant>,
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
                if self.revision.is_none()
                    && current.cursor.position == state.cursor.position
                    && !state
                        .rows
                        .iter()
                        .any(|span| span.row == state.cursor.position.y)
                {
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
            early: None,
        }
    }

    pub(in crate::tui::runner) fn input(&mut self, pane: Id, now: Instant) {
        if self
            .priority
            .as_ref()
            .is_none_or(|slot| slot.pane != pane || now >= slot.until)
        {
            self.priority = Some(Priority {
                pane,
                until: now + PRIORITY,
                revision: None,
            });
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
        if self
            .priority
            .as_ref()
            .is_some_and(|slot| now < slot.until && slot.visible(app))
        {
            if now < self.at + FRAME && self.advance(app, now) == Some(Duration::ZERO) {
                self.early = Some(now);
            }
            self.cancel();
        }
        self.at = now;
        self.size = size;
    }

    fn advance(&self, app: &App, now: Instant) -> Option<Duration> {
        let slot = self.priority.as_ref()?;
        let at = self.early.map_or(now, |at| (at + FRAME).max(now));
        (at < slot.until && slot.visible(app)).then_some(at.saturating_duration_since(now))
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
            terminal.present(self.app.paint()?)?;
            self.counts[2] = self.counts[2].saturating_add(u64::from(self.app.projecting()));
            self.app.clean();
            self.presentation.paint(&self.app, self.size, now);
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

    #[test]
    fn vertical() {
        assert_eq!(settle(true), Duration::from_millis(55));
        assert_eq!(settle(false), Duration::from_millis(40));
        let start = Instant::now();
        let time = |millis| start + Duration::from_millis(millis);
        let mut paint = Presentation::new(start);
        let id = Id::new(1).unwrap();
        let app = App::new(id, id, terminal::Extent::new(56, 49).unwrap());
        let delay = |paint: &Presentation, now, size, resize| paint.delay(&app, now, size, resize);
        paint.paint(&app, (56, 49), start);

        let first = Resize::change(time(4), true, None);
        assert_eq!(
            delay(&paint, time(4), (56, 47), Some(first)),
            Duration::ZERO
        );
        assert_eq!(
            delay(&paint, time(4), (58, 47), Some(first)),
            Duration::from_millis(12)
        );
        paint.paint(&app, (56, 47), time(4));
        assert_eq!(
            delay(&paint, time(6), (56, 47), Some(first)),
            Duration::from_millis(14)
        );

        let second = Resize::change(time(6), true, Some(first));
        assert_eq!(
            delay(&paint, time(6), (56, 45), Some(second)),
            Duration::from_millis(14)
        );
        assert_eq!(
            delay(&paint, time(20), (56, 45), Some(second)),
            Duration::ZERO
        );

        paint.paint(&app, (56, 45), time(47));
        let next = Resize::change(time(48), true, Some(second));
        assert_eq!(
            delay(&paint, time(48), (56, 49), Some(next)),
            Duration::ZERO
        );
    }
}
