use super::super::Runner;
use std::time::{Duration, Instant};

pub(in crate::tui::runner) const FRAME: Duration = Duration::from_millis(16);
pub(in crate::tui::runner) const SETTLE: Duration = Duration::from_millis(40);
pub(in crate::tui::runner) const VERTICAL: Duration = Duration::from_millis(55);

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
    input: Option<Instant>,
    leading: bool,
}

impl Presentation {
    pub(in crate::tui::runner) fn new(at: Instant) -> Self {
        Self {
            at,
            size: (0, 0),
            input: None,
            leading: false,
        }
    }

    pub(in crate::tui::runner) fn input(&mut self, now: Instant) {
        self.leading |= self
            .input
            .is_none_or(|at| now.saturating_duration_since(at) >= FRAME);
        self.input = Some(now);
    }

    pub(in crate::tui::runner) fn paint(&mut self, size: (u16, u16), now: Instant) {
        self.at = now;
        self.size = size;
        self.leading = false;
    }

    fn delay(&self, now: Instant, size: (u16, u16), resize: Option<Resize>) -> Duration {
        let vertical = size.0 == self.size.0 && size.1 != self.size.1;
        let immediate = resize.is_some_and(|resize| resize.immediate && self.at < resize.at);
        if self.leading || (vertical && immediate) {
            return Duration::ZERO;
        }
        FRAME.saturating_sub(now.duration_since(self.at))
    }
}

impl Runner {
    pub(in crate::tui::runner) fn cadence(&self, presentation: &Presentation) -> Duration {
        let resize = self
            .resized
            .filter(|_| cfg!(all(target_os = "windows", target_arch = "x86_64")));
        presentation.delay(Instant::now(), self.size, resize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading() {
        let now = Instant::now();
        let mut paint = Presentation::new(now);
        let size = (80, 24);
        paint.paint(size, now);

        let first = now + Duration::from_millis(2);
        paint.input(first);
        assert_eq!(paint.delay(first, size, None), Duration::ZERO);
        paint.paint(size, first);

        let second = now + Duration::from_millis(6);
        paint.input(second);
        assert_eq!(paint.delay(second, size, None), Duration::from_millis(12));
    }

    #[test]
    fn vertical() {
        assert_eq!(settle(true), Duration::from_millis(55));
        assert_eq!(settle(false), Duration::from_millis(40));
        let start = Instant::now();
        let time = |millis| start + Duration::from_millis(millis);
        let mut paint = Presentation::new(start);
        paint.paint((56, 49), start);

        let first = Resize::change(time(4), true, None);
        assert_eq!(paint.delay(time(4), (56, 47), Some(first)), Duration::ZERO);
        assert_eq!(
            paint.delay(time(4), (58, 47), Some(first)),
            Duration::from_millis(12)
        );
        paint.paint((56, 47), time(4));
        assert_eq!(
            paint.delay(time(6), (56, 47), Some(first)),
            Duration::from_millis(14)
        );

        let second = Resize::change(time(6), true, Some(first));
        assert_eq!(
            paint.delay(time(6), (56, 45), Some(second)),
            Duration::from_millis(14)
        );
        assert_eq!(
            paint.delay(time(20), (56, 45), Some(second)),
            Duration::ZERO
        );

        paint.paint((56, 45), time(47));
        let next = Resize::change(time(48), true, Some(second));
        assert_eq!(paint.delay(time(48), (56, 49), Some(next)), Duration::ZERO);
    }
}
