use super::*;
use protocol::wire::mount::{Domain, Front, Origin, Sample};

const LIFETIME: u64 = 5_000_000_000;

pub(super) struct Follow {
    actor: Id,
    grant: u64,
    stamp: u64,
    domain: Domain,
}

impl Follow {
    pub(super) fn remaining(&self, stamp: u64) -> Duration {
        Duration::from_nanos(LIFETIME.saturating_sub(stamp.saturating_sub(self.stamp)))
    }
}

impl Host {
    pub(super) fn follow(
        &mut self,
        scope: Scope,
        actor: Id,
        domain: Domain,
    ) -> Result<(), Failure> {
        let namespace = &domain.namespace;
        if self.mounts.offers.get(&actor) != Some(&scope) {
            return Err(Failure::Target);
        }
        self.world.watch(actor, Target::Pane(scope.pane))?;
        self.mounts.domains(&domain.provider, &domain.additional)?;
        if namespace.is_empty() || namespace.len() > 256 || namespace.chars().any(char::is_control)
        {
            return Err(Failure::Payload);
        }
        self.mounts.select(scope.clone(), None, Vec::new())?;
        let entry = self.mounts.entries.get_mut(&scope.pane).unwrap();
        entry.follow = Some(Follow {
            actor,
            grant: scope.generation,
            stamp: crate::sampled(),
            domain,
        });
        entry.binding.front = Some(Front::Waiting);
        self.mounts.offers.remove(&actor);
        Ok(())
    }

    pub(super) fn sample(
        &mut self,
        actor: Id,
        scope: &Scope,
        sample: Sample,
    ) -> Result<(), Failure> {
        let entry = self
            .mounts
            .entries
            .get_mut(&scope.pane)
            .ok_or(Failure::Stale)?;
        let follow = entry.follow.as_mut().ok_or(Failure::Stale)?;
        let now = crate::sampled();
        if follow.actor != actor || follow.grant != scope.generation {
            return Err(Failure::Stale);
        }
        if sample.stamp <= follow.stamp || sample.stamp > now || now - sample.stamp >= LIFETIME {
            return Err(Failure::Stale);
        }
        if sample.thread.as_ref().is_some_and(|id| !Sample::valid(id)) {
            return Err(Failure::Payload);
        }
        let source = sample.thread.map(|session| Source {
            provider: follow.domain.provider.clone(),
            origin: Origin {
                runtime: "codex".into(),
                namespace: follow.domain.namespace.clone(),
                session,
            },
        });
        let front = if source.is_some() {
            Front::Confirmed(
                crate::manifest::now().saturating_sub((now - sample.stamp) / 1_000_000_000),
            )
        } else {
            Front::Waiting
        };
        follow.stamp = sample.stamp;
        if entry.binding.source == source && entry.binding.front.as_ref() == Some(&front) {
            return Ok(());
        }
        entry.update(source, front)?;
        let message = Message::Binding(entry.binding.clone());
        self.announce(scope.pane, message)
    }

    pub(super) fn expire(&mut self) -> Result<(), Failure> {
        self.mounts.offers.retain(|actor, scope| {
            self.clients.contains_key(actor) && self.world.pane(scope.pane).is_some()
        });
        let now = crate::sampled();
        let mut updates = Vec::new();
        for (pane, entry) in &mut self.mounts.entries {
            let Some(follow) = &entry.follow else {
                continue;
            };
            let lost = !self.clients.contains_key(&follow.actor);
            if lost
                || (entry.binding.source.is_some() && now.saturating_sub(follow.stamp) >= LIFETIME)
            {
                if lost {
                    entry.follow = None;
                }
                entry.update(None, if lost { Front::Lost } else { Front::Waiting })?;
                updates.push((*pane, Message::Binding(entry.binding.clone())));
            }
        }
        for (pane, message) in updates {
            self.announce(pane, message)?;
        }
        Ok(())
    }
}

impl Entry {
    fn update(&mut self, source: Option<Source>, front: Front) -> Result<(), Failure> {
        let binding = &mut self.binding;
        if binding.source != source {
            binding.scope.generation = binding
                .scope
                .generation
                .checked_add(1)
                .ok_or(Failure::Capacity)?;
            binding.source = source;
            binding.state = Default::default();
            binding.additional.clear();
            if binding.source.is_some()
                && let Some(follow) = &self.follow
            {
                binding.additional.extend(
                    follow
                        .domain
                        .additional
                        .iter()
                        .map(|name| (name.clone(), Default::default())),
                );
            }
            let now = Instant::now();
            self.due = binding
                .domains()
                .map(|(name, _)| (name.to_owned(), now))
                .collect();
        }
        binding.front = Some(front);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering() {
        let pane = Id::new(7).unwrap();
        let actor = Id::new(11).unwrap();
        let scope = Scope {
            pane,
            instance: [0; 16],
            generation: 3,
        };
        let mut host = Host::new();
        host.mounts.select(scope.clone(), None, Vec::new()).unwrap();
        let entry = host.mounts.entries.get_mut(&pane).unwrap();
        entry.follow = Some(Follow {
            actor,
            grant: 3,
            stamp: 0,
            domain: Domain {
                provider: "one".into(),
                namespace: "test".into(),
                additional: vec!["two".into()],
            },
        });
        let a = "00000000-0000-0000-0000-00000000000a";
        let b = "00000000-0000-0000-0000-00000000000b";
        let sample = |thread: &str| Sample {
            stamp: crate::sampled(),
            thread: Some(thread.into()),
        };
        let first = sample(a);
        host.sample(actor, &scope, first.clone()).unwrap();
        let generation = host.mounts.entries[&pane].binding.scope.generation;
        host.sample(actor, &scope, sample(a)).unwrap();
        assert_eq!(
            host.mounts.entries[&pane].binding.scope.generation,
            generation
        );
        host.sample(actor, &scope, sample(b)).unwrap();
        host.sample(actor, &scope, sample(a)).unwrap();
        let current = host.mounts.entries[&pane].binding.clone();
        assert_eq!(current.scope.generation, generation + 2);
        assert_eq!(current.domains().count(), 2);
        assert_eq!(host.sample(actor, &scope, first), Err(Failure::Stale));
        assert_eq!(host.sample(pane, &scope, sample(b)), Err(Failure::Stale));
        assert_eq!(
            host.sample(actor, &current.scope, sample(b)),
            Err(Failure::Stale)
        );
        assert_eq!(current, host.mounts.entries[&pane].binding);
        host.mounts.select(current.scope, None, Vec::new()).unwrap();
        assert_eq!(host.sample(actor, &scope, sample(a)), Err(Failure::Stale));
    }
}
