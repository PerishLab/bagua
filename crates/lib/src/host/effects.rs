use super::{Host, pane::Pane};
use protocol::{Failure, Request, Status, wire::Fault};
use terminal::Extent;
use workspace::{Id, Operation, Target};

pub(super) struct Closing {
    pub actor: Id,
    pub request: u64,
    pub panes: Vec<Id>,
}

impl Host {
    pub(super) fn operation(
        &mut self,
        actor: Id,
        request: u64,
        operation: Operation,
    ) -> Result<(), Failure> {
        let mut world = self.world.clone();
        let reply = crate::evaluate(
            &mut world,
            actor,
            Request::identified(request, protocol::Command::Workspace(operation))?,
        );
        let status = reply.result?;
        validate(&world, &self.panes)?;
        let changed = shape(&self.world) != shape(&world);
        self.world = world;
        if changed {
            self.layout = self.world.revision();
        }
        let retired = match &status {
            Status::Accepted(protocol::Intent::Retire(change)) => change.retired.clone(),
            _ => Vec::new(),
        };
        self.reply(actor, request, Ok(status))?;
        let result = self.geometry()?.map_or(Ok(()), Err);
        if !retired.is_empty() {
            self.retire(&retired);
            self.closing.push(Closing {
                actor,
                request,
                panes: retired,
            });
            return Ok(());
        }
        self.complete(actor, request, result)
    }

    pub(super) fn extent(&self, id: Id) -> Result<Extent, Failure> {
        let (session, window) = self.world.location(Target::Pane(id))?;
        let session = self.world.session(session).unwrap();
        let window = session.windows().find(|w| Some(w.id()) == window).unwrap();
        let placement = window
            .placements(session.canvas())?
            .into_iter()
            .find(|p| p.pane == id)
            .unwrap();
        Ok(Extent::new(
            placement.rect.geometry.columns(),
            placement.rect.geometry.rows(),
        )
        .unwrap())
    }

    fn live(&self) -> Vec<Id> {
        self.world
            .snapshot()
            .sessions()
            .flat_map(|s| s.windows())
            .flat_map(|w| w.panes())
            .map(|p| p.id())
            .collect()
    }

    pub(super) fn exposed(&self, id: Id) -> bool {
        let Ok((session, Some(window))) = self.world.location(Target::Pane(id)) else {
            return false;
        };
        if self
            .world
            .session(session)
            .is_some_and(|item| item.selected() == Some(window))
        {
            return true;
        }
        self.clients.iter().any(|(actor, client)| {
            if client.wanted.contains_key(&id) {
                return true;
            }
            if self.world.watch(*actor, Target::Pane(id)).is_err() {
                return false;
            }
            client.watches.contains(Target::Pane(id))
                || client.watches.contains(Target::Window(window))
        })
    }

    pub(super) fn align(&mut self, id: Id) -> Result<Option<Fault>, Failure> {
        let extent = self.extent(id)?;
        if let std::collections::btree_map::Entry::Vacant(entry) = self.panes.entry(id) {
            entry.insert(Pane::new(extent, self.history)?);
        }
        let pane = self.panes.get_mut(&id).unwrap();
        let old = pane.engine.extent();
        if old == extent && pane.aligned {
            return Ok(None);
        }
        pane.aligned = true;
        if old == extent {
            let mut result = None;
            if let Some(process) = &mut pane.process
                && let Err(error) =
                    process.resize(pty::Size::new(extent.width(), extent.height()).unwrap())
            {
                pane.fault = Some(error.clone());
                pane.reported = false;
                result = Some(error);
            }
            return Ok(result);
        }
        let before = (old, pane.engine.position().y, pane.engine.modes().alternate);
        pane.engine.resize(extent).map_err(|_| Failure::Payload)?;
        pane.tracked = pane.engine.revision();
        let after = (extent, pane.engine.position().y);
        pane.reset();
        pane.staged = Some(pane.engine.snapshot());
        let mut result = None;
        if let Some(process) = &mut pane.process
            && let Err(error) =
                process.resize(pty::Size::new(extent.width(), extent.height()).unwrap())
        {
            pane.fault = Some(error.clone());
            pane.reported = false;
            result = Some(error);
        }
        self.resized(id, before, after);
        Ok(result)
    }

    pub(super) fn geometry(&mut self) -> Result<Option<Fault>, Failure> {
        let mut result = None;
        for id in self.live() {
            if !self.panes.contains_key(&id) {
                let extent = self.extent(id)?;
                self.panes.insert(id, Pane::new(extent, self.history)?);
                continue;
            }
            if !self.exposed(id) {
                continue;
            }
            if let Some(error) = self.align(id)? {
                result = Some(error);
            }
        }
        Ok(result)
    }

    pub(super) fn retire(&mut self, ids: &[Id]) {
        for id in ids {
            if let Some(pane) = self.panes.get_mut(id) {
                pane.retiring = true;
                pane.replay = None;
                pane.staged = None;
                if let Some(process) = &mut pane.process
                    && let Err(error) = process.retire()
                {
                    pane.cleanup = Some(error.clone());
                    pane.fault = Some(error);
                }
            }
        }
    }

    pub(super) fn shutdown(&mut self, actor: Id, request: u64) -> Result<(), Failure> {
        self.reply(actor, request, Ok(Status::Admitted))?;
        self.stopping = Some((actor, request));
        let ids: Vec<_> = self.panes.keys().copied().collect();
        self.retire(&ids);
        Ok(())
    }

    pub(super) fn reap(&mut self) -> Result<(), Failure> {
        if self.stopping.is_some() {
            return Ok(());
        }
        let ids: Vec<_> = self
            .panes
            .iter()
            .filter(|(id, pane)| pane.finished() && self.world.pane(**id).is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in &ids {
            self.world.finish(*id)?;
            self.remove(*id);
            let mut pending = Vec::new();
            for (actor, client) in &mut self.clients {
                if let Some(request) = client.wanted.remove(id) {
                    pending.push((*actor, request));
                }
                if client
                    .history
                    .as_ref()
                    .is_some_and(|(_, pane, _)| pane == id)
                {
                    pending.push((*actor, client.history.take().unwrap().0));
                }
            }
            for (actor, request) in pending {
                self.complete(actor, request, Err(Failure::Target.into()))?;
            }
        }
        if !ids.is_empty() {
            self.layout = self.world.revision();
            self.geometry()?;
        }
        Ok(())
    }

    fn remove(&mut self, id: Id) -> Option<Pane> {
        let pane = self.panes.remove(&id)?;
        self.emit(super::Event::Retire(id));
        Some(pane)
    }

    pub(super) fn settle(&mut self) -> Result<(), Failure> {
        let mut remaining = Vec::new();
        for item in std::mem::take(&mut self.closing) {
            if item.panes.iter().any(|id| {
                self.launches.contains_key(id)
                    || self.panes.get(id).is_some_and(|p| p.process.is_some())
            }) {
                remaining.push(item);
                continue;
            }
            let error = item
                .panes
                .iter()
                .filter_map(|id| self.remove(*id))
                .find_map(|p| p.cleanup);
            self.complete(item.actor, item.request, error.map_or(Ok(()), Err))?;
        }
        self.closing = remaining;
        if self.stopped() && !self.finished {
            let (actor, request) = self.stopping.unwrap();
            let error = self.panes.values().find_map(|pane| pane.cleanup.clone());
            self.complete(actor, request, error.map_or(Ok(()), Err))?;
            self.finished = true;
        }
        Ok(())
    }
}

type Shape = (Vec<(Id, Option<Id>)>, Vec<(Id, workspace::Geometry)>);

fn shape(world: &workspace::World) -> Shape {
    let snapshot = world.snapshot();
    let sessions = snapshot
        .sessions()
        .map(|session| (session.id(), session.selected()))
        .collect();
    let panes = snapshot
        .sessions()
        .flat_map(|session| {
            let canvas = session.canvas();
            session
                .windows()
                .filter_map(move |window| window.placements(canvas).ok())
                .flatten()
        })
        .map(|item| (item.pane, item.rect.geometry))
        .collect();
    (sessions, panes)
}

fn validate(
    world: &workspace::World,
    retained: &std::collections::BTreeMap<Id, Pane>,
) -> Result<(), Failure> {
    let snapshot = world.snapshot();
    let mut count = 0;
    let mut cells = 0;
    for session in snapshot.sessions() {
        let size = session.geometry();
        if size.columns() > super::COLUMNS || size.rows() > super::ROWS {
            return Err(Failure::Capacity);
        }
        for window in session.windows() {
            count += window.panes().count();
            for placement in window.placements(session.canvas())? {
                let size = placement.rect.geometry;
                let target = usize::from(size.columns()) * usize::from(size.rows());
                let current = retained.get(&placement.pane).map_or(0, area);
                cells += target.max(current);
            }
        }
    }
    for (id, pane) in retained {
        if world.pane(*id).is_none() {
            count += 1;
            let extent = pane.engine.extent();
            cells += usize::from(extent.width()) * usize::from(extent.height());
        }
    }
    if count > super::PANES || cells > super::CELLS {
        return Err(Failure::Capacity);
    }
    Ok(())
}

fn area(pane: &Pane) -> usize {
    let extent = pane.engine.extent();
    usize::from(extent.width()) * usize::from(extent.height())
}

pub(crate) fn fault(error: pty::Failure) -> Fault {
    Fault {
        code: error.code().into(),
        message: error.to_string().chars().take(512).collect(),
    }
}

#[cfg(test)]
mod tests;
