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

    fn deadline(&self) -> Option<Duration> {
        let now = Instant::now();
        let paint = (self.app.dirty() && !self.suspended).then(|| now + self.cadence(now));
        let keyboard = self.accepting().then(|| self.keyboard.deadline()).flatten();
        let wait = flow::refresh::settle(self.vertical());
        self.app
            .deadline()
            .into_iter()
            .chain(keyboard)
            .chain(paint)
            .chain(self.activity)
            .chain(self.latency.deadline())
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
        bagua::ipc::poll(&mut events, self.deadline())?;
        Ok(())
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub(in crate::tui::runner) fn pause(
        &self,
        terminal: &Terminal,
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
            .deadline()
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
        let echo = self.latency.interval();
        crate::observation::metrics::client(scope, current, self.measured, echo);
        self.measured = current;
    }

    pub(in crate::tui::runner) fn observe(&mut self) -> Result<(), Error> {
        if self.leaving.is_some() || self.recovery.is_some() || self.jobs.len() >= 16 {
            return Ok(());
        }
        if let Some(report) = self.latency.report(Instant::now(), false) {
            self.submit(Command::Observe(Box::new(report)), Job::Ordinary)?;
        }
        Ok(())
    }

    pub(in crate::tui::runner) fn accept(&mut self, message: Message) -> Result<(), Error> {
        let now = Instant::now();
        let update = Update::from(&message);
        let before = update.and_then(|item| {
            self.app
                .screen(item.pane)
                .map(|screen| (screen.revision, screen.cursor))
        });
        self.presentation.accept(&mut self.app, message, now)?;
        if let Some(item) = update {
            let after = self
                .app
                .screen(item.pane)
                .map(|view| (view.revision, view.cursor));
            let advanced = after.is_some_and(|(cur, _)| cur == item.revision)
                && before.map(|(rev, _)| rev) < Some(item.revision);
            let visible = item.screen || item.rows > 0 || before.map(|b| b.1) != after.map(|a| a.1);
            if self.app.focus() == Some(item.pane) && advanced && visible {
                let priority = self.presentation.prioritized(&self.app, now);
                self.latency
                    .received(item.pane, (item.rows, priority, item.screen), now);
            }
        }
        if self
            .latency
            .pane()
            .is_some_and(|pane| self.app.focus() != Some(pane))
        {
            self.latency.cancel();
        }
        Ok(())
    }

    pub(in crate::tui::runner) fn copies(&mut self, terminal: &mut Terminal) {
        while let Some(copy) = self.app.copying() {
            if !terminal.copy(copy) {
                break;
            }
            self.app.copied();
        }
    }

    pub(in crate::tui::runner) fn settled(&self) -> bool {
        if self.app.copying().is_some() {
            return false;
        }
        match (
            self.queue.front(),
            self.jobs.first_key_value(),
            self.intents.front(),
        ) {
            (None, None, None) => self.gate() == intent::Gate::Open,
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
struct Update {
    pane: Id,
    rows: u16,
    screen: bool,
    revision: terminal::Revision,
}

impl Update {
    fn from(message: &Message) -> Option<Self> {
        match message {
            Message::Screen { pane, state } => Some(Self {
                pane: *pane,
                rows: state.extent.height(),
                screen: true,
                revision: state.revision,
            }),
            Message::Patch { pane, state } => Some(Self {
                pane: *pane,
                rows: state.rows.len().min(u16::MAX as usize) as u16,
                screen: false,
                revision: state.revision,
            }),
            _ => None,
        }
    }
}
