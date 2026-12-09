mod front;
mod provider;
mod refresh;
mod selection;

use super::Host;
use crate::config::Provider;
use protocol::{
    Failure, Status,
    wire::{
        Fault, Message,
        mount::{Action, Binding, Location, Page, Scope, Source},
    },
};
use std::{
    collections::BTreeMap,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use workspace::{Id, Target};

#[derive(Default)]
pub(in crate::host) struct Mounts {
    providers: BTreeMap<String, Provider>,
    entries: BTreeMap<Id, Entry>,
    jobs: Vec<Job>,
    offers: BTreeMap<Id, Scope>,
}

struct Entry {
    binding: Binding,
    follow: Option<front::Follow>,
    due: BTreeMap<String, Instant>,
}

struct Job {
    scope: Scope,
    provider: String,
    reader: Option<(Id, u64)>,
    task: JoinHandle<Result<Page, Fault>>,
    wake: std::os::unix::net::UnixStream,
}

impl Drop for Mounts {
    fn drop(&mut self) {
        for job in self.jobs.drain(..) {
            let _ = job.task.join();
        }
    }
}

impl Mounts {
    pub(in crate::host) fn events<'a>(&'a self, events: &mut Vec<rustix::event::PollFd<'a>>) {
        use rustix::event::{PollFd, PollFlags};
        events.extend(
            self.jobs
                .iter()
                .map(|job| PollFd::new(&job.wake, PollFlags::IN)),
        );
    }

    pub(in crate::host) fn deadline(&self) -> Option<Instant> {
        let now = Instant::now();
        let stamp = crate::sampled();
        let due = self.entries.values().flat_map(|entry| {
            entry
                .due
                .iter()
                .filter(|(name, _)| self.jobs.len() < 3 && self.room(name, 2))
                .map(|(_, at)| *at)
                .chain(
                    entry
                        .follow
                        .as_ref()
                        .filter(|_| entry.binding.source.is_some())
                        .map(|follow| now + follow.remaining(stamp)),
                )
        });
        due.min()
    }

    pub(in crate::host) fn pending(&self, actor: Id) -> bool {
        self.jobs
            .iter()
            .any(|job| job.reader.is_some_and(|(id, _)| id == actor))
    }

    fn room(&self, name: &str, limit: usize) -> bool {
        self.providers.len() == 1
            || self.jobs.iter().filter(|job| job.provider == name).count() < limit
    }

    fn spawn(
        &mut self,
        target: (Scope, String),
        reader: Option<(Id, u64)>,
        location: Location,
    ) -> Result<(), Failure> {
        let (scope, name) = target;
        if self.jobs.len() >= 4 || !self.room(&name, 3) {
            return Err(Failure::Capacity);
        }
        let binding = &self
            .entries
            .get(&scope.pane)
            .ok_or(Failure::Target)?
            .binding;
        if !binding.domains().any(|(domain, _)| domain == name) {
            return Err(Failure::Target);
        }
        let origin = binding
            .source
            .as_ref()
            .ok_or(Failure::Target)?
            .origin
            .clone();
        let provider = self
            .providers
            .get(&name)
            .ok_or(Failure::Unavailable)?
            .clone();
        let (wake, notify) = std::os::unix::net::UnixStream::pair().map_err(|_| Failure::Native)?;
        let task = std::thread::Builder::new()
            .name("bagua-provider".into())
            .spawn(move || {
                let _notify = notify;
                provider::query(provider, origin, location)
            })
            .map_err(|_| Failure::Native)?;
        self.jobs.push(Job {
            scope,
            provider: name,
            reader,
            task,
            wake,
        });
        Ok(())
    }
}

impl Host {
    pub(in crate::host) fn offer(
        &mut self,
        actor: Id,
        scope: Scope,
        expected: u32,
        observed: u32,
    ) -> Result<(), Failure> {
        if expected != observed
            || self
                .world
                .pane(scope.pane)
                .is_none_or(|pane| pane.state() != workspace::State::Running)
        {
            return Err(Failure::Target);
        }
        let generation = self
            .mounts
            .entries
            .get(&scope.pane)
            .map_or(0, |entry| entry.binding.scope.generation);
        if generation != scope.generation {
            return Err(Failure::Stale);
        }
        self.mounts.offers.insert(actor, scope);
        Ok(())
    }

    pub fn providers(&mut self, config: &crate::config::Host) {
        self.mounts.providers.clone_from(&config.providers);
    }

    pub(in crate::host) fn mount(
        &mut self,
        actor: Id,
        request: u64,
        command: (Scope, Action),
    ) -> Result<(), Failure> {
        let (scope, action) = command;
        if scope.instance != self.instance {
            return Err(Failure::Target);
        }
        let pane = scope.pane;
        self.world.watch(actor, Target::Pane(pane))?;
        let current = self
            .mounts
            .entries
            .get(&pane)
            .map_or(0, |entry| entry.binding.scope.generation);
        if matches!(action, Action::Show) {
            let binding = self
                .mounts
                .entries
                .get(&pane)
                .map(|entry| entry.binding.clone())
                .unwrap_or_else(|| {
                    Binding::empty(Scope {
                        generation: current,
                        ..scope
                    })
                });
            self.reply(actor, request, Ok(Status::Admitted))?;
            self.deliver(actor, Message::Binding(binding))?;
            return self.complete(actor, request, Ok(()));
        }

        if self
            .world
            .pane(pane)
            .is_none_or(|item| item.state() != workspace::State::Running)
        {
            return Err(Failure::Target);
        }
        if let Action::Sample(sample) = action {
            self.sample(actor, &scope, sample)?;
            self.reply(actor, request, Ok(Status::Admitted))?;
            return self.complete(actor, request, Ok(()));
        }
        if current != scope.generation {
            return Err(Failure::Stale);
        }
        match action {
            Action::Show => unreachable!(),
            Action::Sample(_) => unreachable!(),
            Action::Offer => {
                let pid = self.clients[&actor].pid.ok_or(Failure::Identity)?;
                return self.foreground(
                    actor,
                    request,
                    pane,
                    crate::host::foreground::Query::Offer(scope, pid),
                );
            }
            Action::Select(_) | Action::Bind { .. } | Action::Follow { .. } => {}
            Action::Read(location) => {
                let name = self
                    .mounts
                    .entries
                    .get(&pane)
                    .and_then(|entry| entry.binding.source.as_ref())
                    .ok_or(Failure::Target)?
                    .provider
                    .clone();
                return self.query(actor, request, (scope, name, location));
            }
            Action::Query { provider, location } => {
                return self.query(actor, request, (scope, provider, location));
            }
        };
        let (session, _) = self.world.location(Target::Pane(pane))?;
        self.world
            .session(session)
            .ok_or(Failure::Target)?
            .require(actor)?;
        match action {
            Action::Select(source) => self.mounts.select(scope, source, Vec::new())?,
            Action::Bind { source, additional } => {
                self.mounts.select(scope, Some(source), additional)?
            }
            Action::Follow { actor, domain } => self.follow(scope, actor, domain)?,
            _ => unreachable!(),
        }
        self.reply(actor, request, Ok(Status::Admitted))?;
        let message = Message::Binding(self.mounts.entries[&pane].binding.clone());
        self.announce(pane, message.clone())?;
        self.deliver(actor, message)?;
        self.complete(actor, request, Ok(()))
    }

    fn query(
        &mut self,
        actor: Id,
        request: u64,
        target: (Scope, String, Location),
    ) -> Result<(), Failure> {
        let (scope, name, location) = target;
        if !location.valid() {
            return Err(Failure::Payload);
        }
        if self
            .mounts
            .jobs
            .iter()
            .any(|job| job.provider == name && job.reader.is_some_and(|(id, _)| id == actor))
        {
            return Err(Failure::Pending);
        }
        self.mounts
            .spawn((scope, name), Some((actor, request)), location)?;
        self.reply(actor, request, Ok(Status::Admitted))
    }

    pub(in crate::host) fn bindings(&mut self, actor: Id) -> Result<(), Failure> {
        let states: Vec<_> = self
            .mounts
            .entries
            .iter()
            .filter(|(pane, entry)| {
                (entry.binding.source.is_some() || entry.binding.front.is_some())
                    && self.watching(actor, **pane)
            })
            .map(|(_, entry)| entry.binding.clone())
            .collect();
        for state in states {
            self.deliver(actor, Message::Binding(state))?;
        }
        Ok(())
    }
}
