mod provider;
mod refresh;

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
}

struct Entry {
    binding: Binding,
    due: Instant,
}

struct Job {
    scope: Scope,
    reader: Option<(Id, u64)>,
    task: JoinHandle<Result<Page, Fault>>,
}

impl Drop for Mounts {
    fn drop(&mut self) {
        for job in self.jobs.drain(..) {
            let _ = job.task.join();
        }
    }
}

impl Mounts {
    pub(in crate::host) fn pending(&self, actor: Id) -> bool {
        self.jobs
            .iter()
            .any(|job| job.reader.is_some_and(|(id, _)| id == actor))
    }

    fn spawn(
        &mut self,
        scope: Scope,
        reader: Option<(Id, u64)>,
        location: Location,
    ) -> Result<(), Failure> {
        if self.jobs.len() >= 4 {
            return Err(Failure::Capacity);
        }
        let source = self
            .entries
            .get(&scope.pane)
            .and_then(|entry| entry.binding.source.as_ref())
            .ok_or(Failure::Target)?;
        let provider = self
            .providers
            .get(&source.provider)
            .ok_or(Failure::Unavailable)?
            .clone();
        let origin = source.origin.clone();
        let task = std::thread::Builder::new()
            .name("bagua-provider".into())
            .spawn(move || provider::query(provider, origin, location))
            .map_err(|_| Failure::Native)?;
        self.jobs.push(Job {
            scope,
            reader,
            task,
        });
        Ok(())
    }
}

impl Host {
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
                .unwrap_or(Binding {
                    scope: Scope {
                        generation: current,
                        ..scope
                    },
                    source: None,
                    summary: String::new(),
                    confirmed: None,
                    error: None,
                });
            self.reply(actor, request, Ok(Status::Admitted))?;
            self.deliver(actor, Message::Binding(binding))?;
            return self.complete(actor, request, Ok(()));
        }
        if current != scope.generation {
            return Err(Failure::Stale);
        }
        if self
            .world
            .pane(pane)
            .is_none_or(|item| item.state() != workspace::State::Running)
        {
            return Err(Failure::Target);
        }
        match action {
            Action::Show => unreachable!(),
            Action::Select(source) => {
                let (session, _) = self.world.location(Target::Pane(pane))?;
                self.world
                    .session(session)
                    .ok_or(Failure::Target)?
                    .require(actor)?;
                self.select(scope, source)?;
                self.reply(actor, request, Ok(Status::Admitted))?;
                let message = Message::Binding(self.mounts.entries[&pane].binding.clone());
                self.announce(pane, message.clone())?;
                self.deliver(actor, message)?;
                self.complete(actor, request, Ok(()))
            }
            Action::Read(location) => {
                if !location.valid() {
                    return Err(Failure::Payload);
                }
                if self.mounts.pending(actor) {
                    return Err(Failure::Pending);
                }
                self.mounts.spawn(scope, Some((actor, request)), location)?;
                self.reply(actor, request, Ok(Status::Admitted))
            }
        }
    }

    fn select(&mut self, mut scope: Scope, source: Option<Source>) -> Result<(), Failure> {
        if let Some(source) = &source {
            if !self.mounts.providers.contains_key(&source.provider) {
                return Err(Failure::Unavailable);
            }
            let origin = &source.origin;
            if [&origin.runtime, &origin.namespace, &origin.session]
                .into_iter()
                .any(|value| {
                    value.is_empty() || value.len() > 256 || value.chars().any(char::is_control)
                })
            {
                return Err(Failure::Payload);
            }
        }
        scope.generation = scope.generation.checked_add(1).ok_or(Failure::Capacity)?;
        let pane = scope.pane;
        let binding = Binding {
            scope,
            source,
            summary: String::new(),
            confirmed: None,
            error: None,
        };
        self.mounts.entries.insert(
            pane,
            Entry {
                binding,
                due: Instant::now(),
            },
        );
        Ok(())
    }

    pub(in crate::host) fn bindings(&mut self, actor: Id) -> Result<(), Failure> {
        let states: Vec<_> = self
            .mounts
            .entries
            .iter()
            .filter(|(pane, entry)| entry.binding.source.is_some() && self.watching(actor, **pane))
            .map(|(_, entry)| entry.binding.clone())
            .collect();
        for state in states {
            self.deliver(actor, Message::Binding(state))?;
        }
        Ok(())
    }
}
