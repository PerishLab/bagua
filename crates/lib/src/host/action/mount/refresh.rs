use super::*;
impl Host {
    pub(in crate::host) fn refresh(&mut self) -> Result<(), Failure> {
        self.mounts.entries.retain(|id, _| {
            self.world
                .pane(*id)
                .is_some_and(|p| p.state() == workspace::State::Running)
        });
        self.expire()?;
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
            .flat_map(|entry| {
                entry
                    .due
                    .iter()
                    .map(|(name, time)| (&entry.binding.scope, name, time))
            })
            .filter(|(_, name, time)| **time <= Instant::now() && self.mounts.room(name, 2))
            .min_by_key(|(_, _, time)| **time)
            .map(|(scope, name, _)| (scope.clone(), name.clone()));
        if let Some((scope, name)) = due {
            let pane = scope.pane;
            let result = self
                .mounts
                .spawn((scope, name.clone()), None, Location::root());
            let entry = self.mounts.entries.get_mut(&pane).unwrap();
            entry.due.remove(&name);
            if let Err(failure) = result {
                entry
                    .due
                    .insert(name.clone(), Instant::now() + Duration::from_secs(10));
                entry.binding.state(&name).unwrap().error = Some(failure.message().into());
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
                            provider: Some(job.provider),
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
        entry.due.insert(
            job.provider.clone(),
            Instant::now() + Duration::from_secs(10),
        );
        let summary = entry.binding.state(&job.provider).unwrap();
        match state {
            Ok(page) => {
                summary.confirmed = Some(crate::manifest::now());
                summary.summary = page.summary.chars().take(256).collect();
                summary.error = None;
            }
            Err(fault) => {
                summary.error = Some(fault.message);
                summary.summary.clear();
            }
        }
        let message = Message::Binding(entry.binding.clone());
        self.announce(pane, message)
    }
}
