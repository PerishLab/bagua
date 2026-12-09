use super::Host;
use protocol::{
    Failure, Status,
    wire::{Fault, Foreground, Message},
};
use workspace::{Id, Target};

use std::time::{Duration, Instant};

pub(super) enum Query {
    Describe,
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    Offer(protocol::wire::mount::Scope, u32),
}

pub(super) struct Pending {
    pub actor: Id,
    request: u64,
    started: Instant,
    query: Query,
}

impl Pending {
    pub fn deadline(&self) -> Instant {
        self.started + Duration::from_millis(500)
    }
}

impl Host {
    pub(super) fn describe(&mut self, actor: Id, request: u64, pane: Id) -> Result<(), Failure> {
        self.world.watch(actor, Target::Pane(pane))?;
        self.foreground(actor, request, pane, Query::Describe)
    }

    pub(super) fn foreground(
        &mut self,
        actor: Id,
        request: u64,
        pane: Id,
        query: Query,
    ) -> Result<(), Failure> {
        if self.foreground.contains_key(&pane) {
            return Err(Failure::Pending);
        }
        let started = Instant::now();
        let result = self
            .panes
            .get_mut(&pane)
            .and_then(|pane| pane.process.as_mut())
            .ok_or_else(|| Fault::from(Failure::Unavailable))
            .and_then(crate::keeper::Runner::describe);
        self.reply(actor, request, Ok(Status::Admitted))?;
        let pending = Pending {
            actor,
            request,
            started,
            query,
        };
        if matches!(result, Ok(Some(_))) {
            self.telemetry
                .host
                .probe
                .record(super::metrics::micros(started.elapsed()));
        }
        match result {
            Ok(None) => {
                self.foreground.insert(pane, pending);
                Ok(())
            }
            Ok(Some(state)) => self.described(pane, pending, Ok(state)),
            Err(fault) => self.described(pane, pending, Err(fault)),
        }
    }

    pub(super) fn contexts(&mut self) -> Result<(), Failure> {
        let now = Instant::now();
        let mut ready = Vec::new();
        for (&id, pending) in &self.foreground {
            let result = self
                .panes
                .get_mut(&id)
                .filter(|pane| !pane.retiring)
                .and_then(|pane| pane.process.as_mut())
                .map(|process| process.context())
                .unwrap_or_else(|| Some(Err(Failure::Unavailable.into())));
            if now >= pending.deadline() {
                ready.push((id, Err(Failure::Unavailable.into())));
            } else if let Some(result) = result {
                ready.push((id, result));
            }
        }
        for (id, result) in ready {
            let pending = self.foreground.remove(&id).unwrap();
            self.described(id, pending, result)?;
        }
        Ok(())
    }

    fn described(
        &mut self,
        pane: Id,
        pending: Pending,
        result: Result<Foreground, Fault>,
    ) -> Result<(), Failure> {
        let Pending {
            actor,
            request,
            started,
            query,
        } = pending;
        self.telemetry
            .host
            .rpc
            .record(super::metrics::micros(started.elapsed()));
        if !self.connected(actor) {
            return Ok(());
        }
        let result = self
            .world
            .watch(actor, Target::Pane(pane))
            .map_err(Failure::from)
            .map_err(Fault::from)
            .and(result);
        let state = match result {
            Ok(state) => state,
            Err(fault) => return self.complete(actor, request, Err(fault)),
        };
        match query {
            Query::Describe => {
                let message = Message::Context {
                    request,
                    pane,
                    state,
                };
                if let Err(failure) = self.clients[&actor].reserve(&message) {
                    return self.complete(actor, request, Err(failure.into()));
                }
                self.deliver(actor, message)?;
            }
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            Query::Offer(scope, pid) => {
                let result = self.offer(actor, scope, pid, state.pid);
                return self.complete(actor, request, result.map_err(Fault::from));
            }
        }
        self.complete(actor, request, Ok(()))
    }
}

pub(crate) fn translate(state: pty::Foreground) -> Result<Foreground, Fault> {
    let pty::Foreground {
        pid,
        session,
        started,
        command,
        cwd,
    } = state;
    let cwd = cwd
        .into_os_string()
        .into_string()
        .map_err(|_| Fault::from(Failure::Payload))?;
    Ok(Foreground {
        pid,
        session,
        started,
        command,
        cwd,
    })
}
