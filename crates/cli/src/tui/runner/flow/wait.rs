use super::super::*;

impl Runner {
    pub(in crate::tui::runner) fn accepting(&self) -> bool {
        let room = self.intents.len() < 64 && self.staged <= 65_536 - terminal::CHUNK;
        self.leaving.is_none() && room
    }

    pub(in crate::tui::runner) fn buffered(&self, now: Instant) -> bool {
        let clear = self.recovery.is_none() && !self.suspended && !self.fenced();
        let intents = !self.intents.is_empty() && clear;
        let keyboard = self.accepting() && self.keyboard.ready(now);
        intents || keyboard
    }

    fn deadline(&self, presentation: &Presentation) -> Option<Duration> {
        let now = Instant::now();
        let paint = (self.app.dirty() && !self.suspended).then(|| now + self.cadence(presentation));
        let keyboard = self.accepting().then(|| self.keyboard.deadline()).flatten();
        let wait = flow::refresh::settle(self.vertical());
        self.app
            .deadline()
            .into_iter()
            .chain(keyboard)
            .chain(paint)
            .chain(self.activity)
            .chain(self.resized.map(|resize| resize.at + wait))
            .chain(
                self.recovery
                    .as_ref()
                    .map(recovery::Recovery::deadline)
                    .or_else(|| self.fence.as_ref().map(intent::Fence::deadline)),
            )
            .chain(self.leaving.map(|at| at + Duration::from_secs(10)))
            .min()
            .map(|at| at.saturating_duration_since(now))
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(in crate::tui::runner) fn pause(
        &self,
        terminal: &Terminal,
        presentation: &Presentation,
        signals: &crate::serve::Signals,
    ) -> Result<(), Error> {
        use rustix::event::{PollFd, PollFlags};
        let mut events = vec![
            self.channel.event(),
            PollFd::from_borrowed_fd(signals.wake(), PollFlags::IN),
            PollFd::from_borrowed_fd(terminal.resize(), PollFlags::IN),
        ];
        let mut tty = PollFlags::empty();
        if self.accepting() && self.keyboard.room() > 0 {
            tty |= PollFlags::IN;
        }
        if terminal.writing() {
            tty |= PollFlags::OUT;
        }
        if !tty.is_empty() {
            events.push(PollFd::from_borrowed_fd(terminal.fd(), tty));
        }
        bagua::ipc::poll(&mut events, self.deadline(presentation))?;
        Ok(())
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub(in crate::tui::runner) fn pause(
        &self,
        terminal: &Terminal,
        presentation: &Presentation,
        signals: &crate::serve::Signals,
    ) -> Result<(), Error> {
        let mut sources = vec![signals.wake()];
        if self.accepting() && self.keyboard.room() > 0 {
            if terminal.ready() {
                return Ok(());
            }
            sources.push(terminal.handle());
        }
        let timeout = self
            .deadline(presentation)
            .into_iter()
            .chain(terminal.writing().then_some(flow::refresh::FRAME))
            .min();
        self.channel.wait(&sources, timeout)?;
        Ok(())
    }

    pub(in crate::tui::runner) fn active(&mut self) {
        if self.scope.is_some() {
            self.activity
                .get_or_insert_with(|| Instant::now() + Duration::from_secs(15));
        }
    }

    pub(in crate::tui::runner) fn measure(&mut self, terminal: &mut Terminal, finished: bool) {
        let Some(scope) = &self.scope else {
            return;
        };
        let Some(at) = self.activity else {
            terminal.measure();
            return;
        };
        if !finished && Instant::now() < at {
            return;
        }
        self.activity = None;
        let mut current = terminal.measure();
        current.resizes = self.counts[0];
        current.reports = self.counts[1];
        current.projections = self.counts[2];
        current.scrolls = self.counts[3];
        crate::observation::metrics::client(scope, current, self.measured);
        self.measured = current;
    }
}
