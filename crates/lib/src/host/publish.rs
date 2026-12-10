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
                if let Some(client) = self.clients.get_mut(&actor) {
                    client.catalogue = !client.catalogue;
                }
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
        let preferred = self.clients[&actor].catalogue;
        for catalog in [preferred, !preferred] {
            let shown = if catalog {
                self.catalog(actor)?
            } else {
                self.view(actor)?
            };
            if shown {
                return Ok(true);
            }
        }
        Ok(false)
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
            return Ok(true);
        }
        Ok(false)
    }

    fn view(&mut self, actor: Id) -> Result<bool, Failure> {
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
                    || (self.watching(actor, **id) && pane.dirty(client.seen.get(id)))
            })
            .map(|(id, _)| *id)
            .collect();
        candidates.sort_by_key(|id| (client.cursor.is_some_and(|cursor| *id <= cursor), *id));
        let Some(id) = candidates.first().copied() else {
            return Ok(false);
        };
        let inspect = client.wanted.contains_key(&id);
        let seen = (!inspect).then(|| client.seen.get(&id).copied()).flatten();
        let pane = self.panes.get_mut(&id).unwrap();
        let (revision, frame) = if !inspect && pane.holding() {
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
        let request = client.wanted.remove(&id);
        if !inspect {
            self.framed(id);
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
