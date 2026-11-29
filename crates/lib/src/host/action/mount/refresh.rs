use super::*;
impl Host {
    pub(in crate::host) fn refresh(&mut self) -> Result<(), Failure> {
        self.mounts.entries.retain(|id, _| {
            self.world
                .pane(*id)
                .is_some_and(|p| p.state() == workspace::State::Running)
        });
        while let Some(index) = self
            .mounts
            .jobs
            .iter()
            .position(|job| job.task.is_finished())
        {
            let job = self.mounts.jobs.swap_remove(index);
            self.harvest(job)?;
        }
        if self.mounts.jobs.len() >= 3 || self.stopping.is_some() {
            return Ok(());
        }
        let due = self
            .mounts
            .entries
            .values()
            .filter(|entry| {
                entry.binding.source.is_some()
                    && entry.due <= Instant::now()
                    && !self
                        .mounts
                        .jobs
                        .iter()
                        .any(|job| job.reader.is_none() && job.scope == entry.binding.scope)
            })
            .min_by_key(|entry| entry.due)
            .map(|entry| entry.binding.scope.clone());
        if let Some(scope) = due {
            let pane = scope.pane;
            if let Err(failure) = self.mounts.spawn(scope, None, Location::root()) {
                let entry = self.mounts.entries.get_mut(&pane).unwrap();
                entry.due = Instant::now() + Duration::from_secs(10);
                entry.binding.error = Some(failure.message().into());
                let message = Message::Binding(entry.binding.clone());
                self.announce(pane, message)?;
            }
        }
        Ok(())
    }

    fn harvest(&mut self, job: Job) -> Result<(), Failure> {
        let state = job
            .task
            .join()
            .unwrap_or_else(|_| Err(provider::fault("failed")));
        let pane = job.scope.pane;
        let entry = self
            .mounts
            .entries
            .get_mut(&pane)
            .filter(|entry| entry.binding.scope == job.scope);
        if let Some((actor, request)) = job.reader {
            if entry.is_none() || self.world.watch(actor, Target::Pane(pane)).is_err() {
                return self.complete(actor, request, Err(Failure::Stale.into()));
            }
            return match state {
                Ok(state) => {
                    self.deliver(
                        actor,
                        Message::Page {
                            request,
                            scope: job.scope,
                            state,
                        },
                    )?;
                    self.complete(actor, request, Ok(()))
                }
                Err(fault) => self.complete(actor, request, Err(fault)),
            };
        }
        let Some(entry) = entry else {
            return Ok(());
        };
        entry.due = Instant::now() + Duration::from_secs(10);
        match state {
            Ok(page) => {
                entry.binding.confirmed = Some(crate::manifest::now());
                entry.binding.summary = page.summary.chars().take(256).collect();
                entry.binding.error = None;
            }
            Err(fault) => {
                entry.binding.error = Some(fault.message);
                entry.binding.summary.clear();
            }
        }
        let message = Message::Binding(entry.binding.clone());
        self.announce(pane, message)
    }
}
