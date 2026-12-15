pub(super) mod latency;
pub(super) mod refresh;
mod wait;
use super::*;

impl Runner {
    pub(super) fn stage(&mut self, gesture: Gesture) -> Result<(), Failure> {
        if self.recovery.is_some() {
            self.app.error("Recovering; input was not admitted");
            return Ok(());
        }
        let bytes = size(&gesture);
        if self.staged + bytes > 65_536 {
            return Err(Failure::Capacity);
        }
        if let Some(pending) = self.intents.back_mut()
            && self.routing.adjacent(pending)
            && let Gesture::Input(protocol::Input::Text(text)) = &mut pending.gesture
            && let Gesture::Input(protocol::Input::Text(extra)) = &gesture
            && text.len() + extra.len() <= terminal::CHUNK
        {
            text.push_str(extra);
            self.staged += bytes;
            return Ok(());
        }
        if self.intents.len() >= 64 {
            return Err(Failure::Capacity);
        }
        self.staged += bytes;
        self.intents.push_back(self.routing.bind(gesture)?);
        Ok(())
    }

    pub(super) fn drain(&mut self) -> Result<(), Error> {
        for _ in 0..16 {
            if self.recovery.is_some() || self.suspended || self.fenced() {
                break;
            }
            let Some(deferred) = self.intents.pop_front() else {
                break;
            };
            self.routing.begin(&deferred);
            let gesture = deferred.gesture;
            self.staged -= size(&gesture);
            if gesture == Gesture::Reload {
                self.reload();
                continue;
            }
            if self.app.done() {
                self.intents.clear();
                self.staged = 0;
                self.refuse("Workspace closed; pending input was not sent");
                break;
            }
            let changing = intent::changing(&gesture);
            let commands = self.app.handle(gesture);
            if changing && let Err(failure) = &commands {
                self.refuse(failure.message());
                break;
            }
            if commands.as_ref().is_ok_and(Vec::is_empty) {
                self.routing.settle(&mut self.intents);
            }
            self.commands(commands)?;
        }
        Ok(())
    }

    pub(super) fn event(&mut self, event: Event) -> Result<(), Error> {
        if self.app.picking() && self.picker(&event) {
            return Ok(());
        }
        if self.app.reading().is_some() {
            match event {
                Event::Key(key) if key.kind == crossterm::event::KeyEventKind::Release => {
                    return Ok(());
                }
                Event::Key(key) => {
                    self.app.navigate(key.code);
                    return Ok(());
                }
                Event::Paste(_) => return Ok(()),
                _ => {}
            }
        }
        if matches!(event, Event::Paste(_)) {
            self.leader = false;
            self.app.prefix(None);
        }
        if self.suspended && matches!(event, Event::Paste(_) | Event::Mouse(_)) {
            self.app.cancel();
            self.app
                .error("Terminal too small; resize or use the configured detach binding");
            return Ok(());
        }
        let commands = match event {
            Event::Key(key) => match self.relaunch(key) {
                Some(command) => Ok(vec![command]),
                None => self.key(key),
            },
            Event::Paste(text) => self
                .stage(Gesture::Input(protocol::Input::Paste(text)))
                .map(|()| Vec::new()),
            Event::Mouse(mouse) => self.mouse(mouse)?,
            Event::Resize(columns, rows) => {
                self.resize((columns, rows));
                return Ok(());
            }
            _ => return Ok(()),
        };
        self.commands(commands)
    }

    pub(super) fn vertical(&self) -> bool {
        self.app.session().is_some_and(|session| {
            let columns = session
                .viewport(self.app.actor())
                .unwrap_or(session.geometry())
                .columns();
            columns == self.app.geometry().columns()
        })
    }

    pub(super) fn sizing(&mut self) -> Result<(), Error> {
        let Some(resize) = self.resized else {
            if !self.deferred || self.app.deferring() || self.leaving.is_some() {
                return Ok(());
            }
            if self.idle() && self.synced() {
                self.deferred = false;
                return self.report();
            }
            return Ok(());
        };
        if resize.at.elapsed() < refresh::settle(self.vertical()) {
            return Ok(());
        }
        self.resized = None;
        if self.app.deferring() || !self.idle() {
            self.deferred = true;
            return Ok(());
        }
        self.deferred = false;
        self.report()
    }

    pub(super) fn resize(&mut self, size: (u16, u16)) {
        if size == self.size {
            return;
        }
        self.counts[0] = self.counts[0].saturating_add(1);
        self.active();
        self.resized = Some(Resize::change(
            Instant::now(),
            self.size.0 == size.0,
            self.resized,
        ));
        self.viewport(size);
    }

    pub(super) fn viewport(&mut self, (columns, rows): (u16, u16)) {
        self.size = (columns, rows);
        let Some(extent) = crate::tui::extent(columns, rows, self.config.decor().status.rows())
        else {
            self.suspended = true;
            return;
        };
        self.suspended = false;
        self.app.resize(extent);
    }

    fn resizing(&self) -> bool {
        self.jobs.values().any(|job| matches!(job, Job::Resize))
            || self
                .queue
                .iter()
                .any(|item| matches!(item.command, Command::Workspace(Operation::Resize { .. })))
    }

    fn synced(&self) -> bool {
        let settled = self
            .watermark
            .is_none_or(|rev| self.app.revision().is_some_and(|cur| cur >= rev));
        settled
            && self.queue.is_empty()
            && !self.jobs.values().any(|job| matches!(job, Job::Resize))
    }

    pub(super) fn report(&mut self) -> Result<(), Error> {
        if self.suspended {
            return Ok(());
        }
        let geometry = self.app.geometry();
        let actor = self.app.actor();
        if self.idle()
            && self.synced()
            && self
                .app
                .session()
                .is_some_and(|session| session.viewport(actor) == Some(geometry))
        {
            return Ok(());
        }
        self.app.shrink(geometry);
        self.commands(Ok(vec![Command::Workspace(Operation::Resize {
            session: self.app.target(),
            geometry,
        })]))
    }

    fn relaunch(&self, key: crossterm::event::KeyEvent) -> Option<Command> {
        if key.code != crossterm::event::KeyCode::Enter
            || key.kind != crossterm::event::KeyEventKind::Press
            || !key.modifiers.is_empty()
        {
            return None;
        }
        if !self.idle() || self.leader || !self.app.controller() {
            return None;
        }
        let pane = self.app.pending()?;
        if self.started.contains(&pane) {
            return None;
        }
        Some(match self.program.clone() {
            Some(program) => Command::Start {
                pane,
                program: Program {
                    cwd: String::new(),
                    ..program
                },
            },
            None => Command::Shell { pane, cwd: None },
        })
    }

    fn mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
    ) -> Result<Result<Vec<Command>, Failure>, Error> {
        self.drain()?;
        if self.idle() {
            return Ok(self.app.mouse(mouse));
        }
        self.app.cancel();
        if !matches!(
            mouse.kind,
            crossterm::event::MouseEventKind::Up(_) | crossterm::event::MouseEventKind::Moved
        ) {
            self.app
                .error("Layout pending or recovering; mouse gesture was not admitted");
        }
        Ok(Ok(Vec::new()))
    }

    pub(super) fn admit(&mut self, command: Command) -> bool {
        if let Command::History { pane, read } = &command {
            let target = *pane;
            let snapshot = read.clone();
            if !self.enqueue(command) {
                self.app.discard(target, &snapshot);
                return false;
            }
            return true;
        }
        let pane = match &command {
            Command::Send { pane, input } if !matches!(input, protocol::Input::Mouse(_)) => {
                Some(*pane)
            }
            _ => None,
        };
        let admitted = self.enqueue(command);
        if admitted && let Some(pane) = pane.filter(|pane| self.app.focus() == Some(*pane)) {
            let now = Instant::now();
            self.presentation.input(pane, now);
            self.latency.admit(pane, now);
        }
        admitted
    }

    pub(super) fn commands(
        &mut self,
        commands: Result<Vec<Command>, Failure>,
    ) -> Result<(), Error> {
        let commands = match commands {
            Ok(commands) => commands,
            Err(error) => {
                self.app.error(error.message());
                return Ok(());
            }
        };
        for command in commands {
            if let Some(geometry) = self.app.restore(&command, self.resizing()) {
                let resize = Command::Workspace(Operation::Resize {
                    session: self.app.target(),
                    geometry,
                });
                if self.admit(resize) {
                    self.deferred = true;
                }
            }
            let changing = intent::mutation(&command);
            if changing {
                self.routing.command()?;
            }
            if !self.admit(command) && changing {
                self.refuse("the layout intent exceeded its admission budget");
            }
        }
        Ok(())
    }
}

pub(super) fn size(gesture: &Gesture) -> usize {
    match gesture {
        Gesture::Input(protocol::Input::Text(text) | protocol::Input::Paste(text)) => text.len(),
        _ => 64,
    }
}
