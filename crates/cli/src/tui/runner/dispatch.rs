use super::*;

impl Runner {
    pub(super) fn pending(&mut self) -> Result<(), Error> {
        if self.jobs.len() >= 16 {
            return Ok(());
        }
        if let Some((pane, cwd)) = self.launches.front().cloned() {
            let command = match self.program.clone() {
                Some(mut program) => {
                    if let Some(cwd) = cwd {
                        program.cwd = cwd;
                    }
                    Command::Start { pane, program }
                }
                None => Command::Shell { pane, cwd },
            };
            if self.submit(command, Job::Start(pane))? {
                self.launches.pop_front();
            }
            return Ok(());
        }
        while let Some(queued) = self.queue.front() {
            if let Command::History { pane, read } = &queued.command
                && !self.app.current(*pane, read)
            {
                let removed = self.queue.pop_front().unwrap();
                self.bytes -= weight(&removed.command);
            } else {
                break;
            }
        }
        let eligible = self.leaving.is_none() && self.recovery.is_none() && !self.fenced();
        if eligible && let Some(command) = self.app.scrolling() {
            self.admit(command);
        }
        let mut dispatched = false;
        while let Some(queued) = self.queue.front().cloned() {
            if self.queue.len() == 1
                && self
                    .wheel
                    .as_mut()
                    .is_some_and(|burst| burst.waiting(Instant::now()))
            {
                return Ok(());
            }
            let sending = matches!(queued.command, Command::Send { .. });
            if !self.dispatch(queued)? {
                return Ok(());
            }
            let command = self.queue.pop_front().unwrap();
            self.bytes -= weight(&command.command);
            if self.queue.is_empty()
                && let Some(burst) = &mut self.wheel
            {
                burst.sent(Instant::now());
            }
            dispatched = true;
            if !sending || self.jobs.len() >= 16 {
                return Ok(());
            }
        }
        if dispatched || !self.queue.is_empty() {
            return Ok(());
        }
        if self.leaving.is_some() || self.recovery.is_some() {
            return Ok(());
        }
        if self.decorate()? {
            return Ok(());
        }
        if let Some(pane) = self.app.missing().into_iter().find(|pane| {
            !self
                .jobs
                .values()
                .any(|job| matches!(job,Job::Inspect(id) if id == pane))
        }) {
            self.submit(Command::Inspect(pane), Job::Inspect(pane))?;
        }
        if let Some(name) = self.app.domain()
            && !self
                .jobs
                .values()
                .any(|job| matches!(job, Job::Mount(p) if p == name))
            && let Some(command) = self.app.query()
        {
            let request = self.next;
            if self.submit(command, Job::Mount(name.to_owned()))? {
                self.app.requested(request);
            }
        }
        self.inspecting()?;
        Ok(())
    }

    pub(super) fn submit(&mut self, command: Command, job: Job) -> Result<bool, Error> {
        if intent::mutation(&command) && self.fence.is_some() {
            return Ok(false);
        }
        if self.jobs.len() >= 16 {
            self.app
                .error("Request budget full; operation was not admitted");
            return Ok(false);
        }
        let request = Request::identified(self.next, command)?;
        match self.channel.send(&request) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                self.app
                    .error("Transport budget full; operation was not admitted");
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        }
        crate::observation::event::Scope(self.scope.as_ref()).receipt(
            crate::observation::event::kind(&request.command),
            (request.id, crate::observation::event::Stage::Sent),
        );
        if matches!(job, Job::Resize) {
            self.counts[1] = self.counts[1].saturating_add(1);
            self.active();
        }
        if let Command::History { pane, read } = &request.command {
            self.counts[3] = self.counts[3].saturating_add(1);
            self.active();
            self.app.bind(self.next, *pane, read);
        }
        if intent::mutation(&request.command) {
            self.fence = Some(intent::Fence::new(&request));
        }
        self.jobs.insert(self.next, job);
        self.next = self.next.checked_add(1).ok_or(Failure::Identity)?;
        Ok(true)
    }
}

impl Runner {
    pub(super) fn mounted(&mut self, message: &Message) -> Result<bool, Error> {
        let request = match message {
            Message::Reply(reply) => reply.request,
            Message::Page { request, .. } | Message::Finished { request, .. } => *request,
            _ => return Ok(false),
        };
        if !matches!(self.jobs.get(&request), Some(Job::Mount(_))) {
            return if matches!(message, Message::Page { .. }) {
                Err(Failure::Target.into())
            } else {
                Ok(false)
            };
        }
        match message {
            Message::Reply(reply) => {
                if let Err(reason) = reply.result {
                    self.app.failed(request, reason.message());
                    self.jobs.remove(&request);
                }
            }
            Message::Page {
                scope,
                provider,
                state,
                ..
            } => self
                .app
                .page(request, (scope.clone(), provider.clone()), state.clone())?,
            Message::Finished { result, .. } => {
                let reason = result
                    .as_ref()
                    .err()
                    .map_or("Provider page missing", |fault| fault.message.as_str());
                self.app.failed(request, reason);
                self.jobs.remove(&request);
            }
            _ => {}
        }
        Ok(true)
    }
}
