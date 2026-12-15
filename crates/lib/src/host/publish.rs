use super::{Host, client::Client};
use protocol::{Failure, wire::Message};
use workspace::{Id, Target};

impl Host {
    pub(super) fn announce(&mut self, pane: Id, message: Message) -> Result<(), Failure> {
        let actors: Vec<_> = self
            .clients
            .keys()
            .copied()
            .filter(|actor| self.watching(*actor, pane))
            .collect();
        for actor in actors {
            self.deliver(actor, message.clone())?;
        }
        Ok(())
    }

    pub(super) fn watching(&self, actor: Id, pane: Id) -> bool {
        let Some(client) = self.clients.get(&actor) else {
            return false;
        };
        let Ok((session, window)) = self.world.location(Target::Pane(pane)) else {
            return false;
        };
        if self.world.watch(actor, Target::Pane(pane)).is_err() {
            return false;
        }
        client.watches.contains(Target::Pane(pane))
            || client.watches.contains(Target::Session(session))
            || window.is_some_and(|id| client.watches.contains(Target::Window(id)))
    }

    fn viewing(&self, actor: Id, pane: Id) -> bool {
        let Some(client) = self.clients.get(&actor) else {
            return false;
        };
        let Ok((session, Some(window))) = self.world.location(Target::Pane(pane)) else {
            return false;
        };
        if self.world.watch(actor, Target::Pane(pane)).is_err() {
            return false;
        }
        if client.watches.contains(Target::Pane(pane))
            || client.watches.contains(Target::Window(window))
        {
            return true;
        }
        let selected = self
            .world
            .session(session)
            .is_some_and(|item| item.selected() == Some(window));
        selected && client.watches.contains(Target::Session(session))
    }

    pub(super) fn publish(&mut self) -> Result<(), Failure> {
        self.publishing = false;
        for client in self.clients.values_mut() {
            client.seen.retain(|id, _| self.world.pane(*id).is_some());
            client
                .observed
                .retain(|id, _| self.world.pane(*id).is_some());
        }
        let actors: Vec<_> = self.clients.keys().copied().collect();
        if actors.is_empty() {
            return Ok(());
        }
        let count = actors.len();
        let mut budget = 2;
        for offset in 0..count {
            let actor = actors[(self.turn + offset) % count];
            if !self.clients.get(&actor).is_some_and(Client::available) {
                continue;
            }
            let shown = self.presentation(actor)?;
            if shown {
                self.telemetry.terminal.published =
                    self.telemetry.terminal.published.saturating_add(1);
                budget -= 1;
            } else if let Some(client) = self.clients.get_mut(&actor) {
                client.resume();
            }
            if budget == 0 {
                self.publishing = true;
                break;
            }
        }
        self.turn = (self.turn + 1) % count;
        Ok(())
    }

    fn presentation(&mut self, actor: Id) -> Result<bool, Failure> {
        if self.past(actor)? {
            return Ok(true);
        }
        let client = &self.clients[&actor];
        let urgent = client.catalog == u64::MAX || client.catalog < self.layout;
        let preferred = urgent || client.catalogue;
        for catalog in [preferred, !preferred] {
            let shown = if catalog {
                self.catalog(actor)?
            } else {
                self.observe(actor)?;
                self.view(actor)?
            };
            if shown {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn observe(&mut self, actor: Id) -> Result<(), Failure> {
        let Some(client) = self.clients.get(&actor) else {
            return Ok(());
        };
        if client.room().is_err() {
            return Ok(());
        }
        let mut pending = Vec::new();
        for (id, pane) in &self.panes {
            if !self.watching(actor, *id) || self.viewing(actor, *id) {
                continue;
            }
            let message = pane.observation(*id);
            if client.observed.get(id) != Some(&message) {
                pending.push(message);
            }
        }
        for message in pending {
            if self.clients.get(&actor).is_none_or(|c| c.room().is_err()) {
                break;
            }
            self.deliver(actor, message)?;
        }
        Ok(())
    }

    fn catalog(&mut self, actor: Id) -> Result<bool, Failure> {
        let client = self.clients.get(&actor).unwrap();
        if client.watches.empty() || client.catalog == self.world.revision() {
            return Ok(false);
        }
        let message = Message::Catalog(self.world.snapshot());
        let client = self.clients.get_mut(&actor).unwrap();
        if client.present(message)? {
            client.catalog = self.world.revision();
            client.catalogue = false;
            self.observe(actor)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn view(&mut self, actor: Id) -> Result<bool, Failure> {
        if !self.clients.contains_key(&actor) {
            return Ok(false);
        }
        let missing: Vec<_> = self.clients[&actor]
            .wanted
            .keys()
            .copied()
            .filter(|id| self.world.watch(actor, Target::Pane(*id)).is_err())
            .collect();
        for id in missing {
            let request = self
                .clients
                .get_mut(&actor)
                .unwrap()
                .wanted
                .remove(&id)
                .unwrap();
            self.complete(actor, request, Err(Failure::Target.into()))?;
        }
        let client = &self.clients[&actor];
        if !client.available() {
            return Ok(false);
        }
        let mut candidates: Vec<_> = self
            .panes
            .iter()
            .filter(|(id, pane)| {
                client.wanted.contains_key(id)
                    || (self.viewing(actor, **id) && pane.dirty(client.seen.get(id)))
            })
            .map(|(id, _)| *id)
            .collect();
        candidates.sort_by_key(|id| (client.cursor.is_some_and(|cursor| *id <= cursor), *id));
        let Some(id) = candidates.first().copied() else {
            return Ok(false);
        };
        self.align(id)?;
        let inspect = self.clients[&actor].wanted.contains_key(&id);
        let seen = (!inspect)
            .then(|| self.clients[&actor].seen.get(&id).copied())
            .flatten();
        let pane = self.panes.get_mut(&id).unwrap();
        let holding = !inspect && pane.holding();
        let (revision, frame) = if holding {
            pane.staged(id, &mut self.telemetry)?
        } else {
            pane.frame(id, seen, &mut self.telemetry)?
        };
        let client = self.clients.get_mut(&actor).unwrap();
        if !client.raw(frame) {
            return Ok(false);
        }
        self.telemetry.ipc.peak = self.telemetry.ipc.peak.max(client.queued() as u64);
        client.cursor = Some(id);
        client.seen.insert(id, revision);
        client.catalogue = true;
        let request = client.wanted.remove(&id);
        if !inspect {
            self.framed(id, actor, holding);
        }
        let observation = self.panes[&id].observation(id);
        if request.is_some() || self.clients[&actor].observed.get(&id) != Some(&observation) {
            self.deliver(actor, observation)?;
        }
        if let Some(request) = request {
            self.complete(actor, request, Ok(()))?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod trace {
    use super::super::pane::Pane;
    use std::time::{Duration, Instant};
    use workspace::Id;

    #[test]
    fn stages() {
        let mut pane =
            Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
        let mut metrics = protocol::wire::Telemetry::default();
        let (actor, observer, start) = (Id::new(1).unwrap(), Id::new(2).unwrap(), Instant::now());
        pane.admitted((actor, 7), start);
        pane.admitted((actor, 8), start + Duration::from_micros(50));
        pane.written(
            (actor, 7),
            start + Duration::from_micros(300),
            &mut metrics.pty,
        );
        pane.ingest(b"", start + Duration::from_millis(1), &mut metrics)
            .unwrap();
        assert_eq!(metrics.pty.response.samples, 0);
        pane.ingest(b"a", start + Duration::from_millis(5), &mut metrics)
            .unwrap();
        pane.published(observer, start + Duration::from_millis(6), &mut metrics.pty);
        assert_eq!(metrics.pty.publish.samples, 0);
        pane.published(
            actor,
            start + Duration::from_micros(5_400),
            &mut metrics.pty,
        );
        assert_eq!(
            (metrics.pty.write.samples, metrics.pty.write.total),
            (1, 300)
        );
        assert_eq!(
            (metrics.pty.response.samples, metrics.pty.response.total),
            (1, 4_700)
        );
        assert_eq!(
            (metrics.pty.publish.samples, metrics.pty.publish.total),
            (1, 400)
        );
        assert!(pane.trace.is_none());
    }

    #[test]
    fn expiry() {
        let mut pane =
            Pane::new(terminal::Extent::new(80, 24).unwrap(), Default::default()).unwrap();
        let mut metrics = protocol::wire::Telemetry::default();
        let (actor, start) = (Id::new(1).unwrap(), Instant::now());
        pane.admitted((actor, 1), start);
        pane.written(
            (actor, 1),
            start + Duration::from_micros(200),
            &mut metrics.pty,
        );
        let late = start + Duration::from_secs(3);
        pane.ingest(b"x", late, &mut metrics).unwrap();
        assert_eq!(metrics.pty.response.samples, 0);
        assert!(pane.trace.is_none());
        let next = late + Duration::from_millis(10);
        pane.admitted((actor, 2), next);
        pane.written(
            (actor, 2),
            next + Duration::from_micros(150),
            &mut metrics.pty,
        );
        pane.ingest(b"y", next + Duration::from_millis(2), &mut metrics)
            .unwrap();
        pane.published(actor, next + Duration::from_secs(3), &mut metrics.pty);
        assert_eq!(
            (
                metrics.pty.write.samples,
                metrics.pty.response.samples,
                metrics.pty.publish.samples
            ),
            (2, 1, 0)
        );
        pane.admitted((actor, 3), next + Duration::from_secs(4));
        pane.failed((actor, 3));
        assert!(pane.trace.is_none());
    }
}
