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

#[cfg(test)]
mod tests {
    use super::super::super::*;
    use bagua::ipc::{Connection, Service};
    use protocol::wire::{Screen, Transition};
    #[cfg(unix)]
    use std::{fs, os::unix::fs::PermissionsExt};
    use std::{sync::Arc, thread};
    use terminal::{Engine, Extent, Revision};
    use workspace::{Entry, Geometry, Target};

    fn alt(r: &mut Runner, pane: Id, extent: Extent, rev: u64) {
        let mut e = Engine::new(extent, 0).unwrap();
        e.feed(b"\x1b[?1049h").unwrap();
        let mut state = Screen::from(&e.frame());
        state.revision = Revision::new(rev);
        r.receive(Message::Screen { pane, state }).unwrap();
    }

    fn pump(r: &mut Runner, check: impl Fn(&Runner) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !check(r) {
            assert!(Instant::now() < end, "timed out");
            let _ = (r.exchange().unwrap(), r.release(), r.drain().unwrap());
            let _ = (r.sizing().unwrap(), r.pending().unwrap());
            r.channel.flush().unwrap();
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn decoupled() {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        #[cfg(windows)]
        bagua::ipc::secure(dir.path()).unwrap();
        let path = dir.path().join("host.sock");
        let mut svc = Service::bind(&path).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let server = thread::spawn(move || drop(svc.run(&flag)));
        let mut conn = Connection::connect(&path).unwrap();
        let mut mon = Connection::connect(&path).unwrap();
        let _ = (conn.receive().unwrap(), mon.receive().unwrap());
        let full = Geometry::new(56, 46).unwrap();
        let shrunk = Geometry::new(56, 27).unwrap();
        let sid = Id::new(1).unwrap();
        let mut send = |i, cmd| conn.send(&Request::identified(i, cmd).unwrap()).unwrap();
        let entry = Entry {
            name: "w".into(),
            viewport: full,
            create: true,
            observe: false,
            fixed: false,
        };
        send(1, Command::Workspace(Operation::Enter(entry)));
        send(2, Command::Workspace(Operation::Window(sid)));
        send(3, Command::Workspace(Operation::Window(sid)));
        let target = Target::Session(sid);
        let sub = Command::Subscribe {
            target,
            after: None,
        };
        send(4, sub);
        let snap = loop {
            if let Message::Catalog(c) = conn.receive().unwrap() {
                break c;
            }
        };
        let actor = snap.sessions().next().unwrap().controller().unwrap();
        let [a, b, c] = [Id::new(3), Id::new(5), Id::new(7)].map(Option::unwrap);
        let mut app = App::new(actor, sid, Extent::new(56, 46).unwrap());
        app.catalog(snap).unwrap();
        let mut runner = Runner::new(conn.channel().unwrap(), app, 5, None);
        let decor = runner.config.decor().status.rows();
        runner.viewport((56, 46 + decor));
        let ok = |r: &Runner, x| r.idle() && r.app.focus() == Some(x) && r.app.screen(x).is_some();
        let geo = |r: &Runner| r.app.session().map(|s| s.geometry());
        let go = |r: &mut Runner, i, x| {
            let cmd = r.app.handle(Gesture::Index(i));
            r.commands(cmd).unwrap();
            pump(r, |r| ok(r, x));
        };
        for (i, x) in [(3, c), (1, a), (2, b), (3, c)] {
            go(&mut runner, i, x);
        }
        let extent = runner.app.screen(c).unwrap().extent;
        alt(&mut runner, c, extent, 100);
        let mut status = |n| {
            let req = Request::identified(n, Command::Status).unwrap();
            mon.send(&req).unwrap();
            loop {
                if let Message::Status { state, .. } = mon.receive().unwrap() {
                    break state.transitions;
                }
            }
        };
        let base = status(1).len();
        runner.event(Event::Resize(56, 27 + decor)).unwrap();
        runner.resized.as_mut().unwrap().at = Instant::now() - flow::refresh::VERTICAL;
        pump(&mut runner, |r| r.idle() && geo(r) == Some(shrunk));
        for (i, x) in [(1, a), (2, b)] {
            go(&mut runner, i, x);
            assert_eq!(geo(&runner), Some(full));
            assert!(runner.app.projecting() && runner.app.deferring());
            assert!(!runner.app.draw().unwrap().is_empty());
        }
        let after = &status(2)[base..];
        let miss = |t: &Transition| t.pane != a.value() && t.pane != b.value();
        let hit = |t: &Transition| t.pane == c.value() && t.height.1 < t.height.0;
        assert!(after.iter().all(miss) && after.iter().any(hit));
        let back = runner.app.handle(Gesture::Index(3));
        runner.commands(back).unwrap();
        pump(&mut runner, |r| r.idle() && r.app.focus() == Some(c));
        alt(&mut runner, c, extent, 200);
        pump(&mut runner, |r| r.idle() && geo(r) == Some(shrunk));
        assert!(!runner.app.deferring());
        let _ = (stop.store(true, Ordering::Relaxed), server.join().unwrap());
    }
}
