pub(super) mod launch;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(super) mod mount;
mod shell;
use super::{Host, pane::Pane};
use protocol::{
    Command, Failure, Outcome, Reply, Request, Status,
    wire::{Fault, Message, Program},
};
use shell::valid;
use workspace::{Id, State, Target};

impl Host {
    pub(super) fn apply(&mut self, actor: Id, request: Request) -> Result<(), Failure> {
        let id = request.id;
        let command = request.check()?;
        if self.stopping.is_some() {
            return Err(Failure::Pending);
        }
        match command {
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            Command::Mount { scope, action } => self.mount(actor, id, (scope, action)),
            #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
            Command::Mount { .. } => Err(Failure::Unavailable),
            Command::Capabilities => {
                self.reply(
                    actor,
                    id,
                    Ok(Status::Applied(Outcome::Profile(crate::profile()))),
                )?;
                self.complete(actor, id, Ok(()))
            }
            Command::Status => self.status(actor, id),
            Command::Drain { manifest } => self.drain(actor, id, manifest),
            Command::Workspace(operation) => self.operation(actor, id, operation),
            Command::Start { pane, program } => self.start(actor, id, (pane, program)),
            Command::Shell { pane, cwd } => self.shell(actor, id, (pane, cwd)),
            Command::Send { pane, input } => self.send(actor, id, (pane, input)),
            Command::Inspect(pane) => self.inspect(actor, id, pane),
            Command::Describe(pane) => self.describe(actor, id, pane),
            Command::History { pane, read } => self.history(actor, id, (pane, read)),
            Command::Subscribe { target, after: _ } => self.subscribe(actor, id, target),
            Command::Unsubscribe(target) => {
                self.clients
                    .get_mut(&actor)
                    .unwrap()
                    .watches
                    .unsubscribe(target);
                self.reply(actor, id, Ok(Status::Admitted))?;
                self.complete(actor, id, Ok(()))
            }
            Command::Shutdown => self.shutdown(actor, id),
        }
    }

    fn authorize(&self, actor: Id, id: Id) -> Result<(Id, Id), Failure> {
        let (session, window) = self.world.location(Target::Pane(id))?;
        let window = window.ok_or(Failure::Target)?;
        self.world.session(session).unwrap().require(actor)?;
        if self.world.pane(id).unwrap().state() != State::Pending || self.launches.contains_key(&id)
        {
            return Err(Failure::Pending);
        }
        Ok((session, window))
    }

    fn start(&mut self, actor: Id, request: u64, data: (Id, Program)) -> Result<(), Failure> {
        let location = self.authorize(actor, data.0)?;
        self.launch(actor, request, location, data)
    }

    fn launch(
        &mut self,
        actor: Id,
        request: u64,
        location: (Id, Id),
        data: (Id, Program),
    ) -> Result<(), Failure> {
        let (session, window) = location;
        let (id, program) = data;
        let extent = self.extent(id)?;
        if let std::collections::btree_map::Entry::Vacant(entry) = self.panes.entry(id) {
            entry.insert(Pane::new(extent, self.history)?);
        }
        self.reply(actor, request, Ok(Status::Admitted))?;
        let size = pty::Size::new(extent.width(), extent.height()).unwrap();
        let cwd = if program.cwd.is_empty() {
            self.saved.get(&id).cloned().unwrap_or_default()
        } else {
            program.cwd
        };
        if valid(&cwd) && self.world.origin(session).is_none() {
            self.world.anchor(session, cwd.clone())?;
        }
        let mut environment: std::collections::BTreeMap<String, String> = program
            .environment
            .into_iter()
            .filter(|(key, _)| !reserved(key))
            .collect();
        if let Some(socket) = &self.socket
            && let Some(text) = socket.to_str()
        {
            environment.insert("BAGUA_SOCKET".into(), text.into());
        }
        environment.insert("BAGUA_SESSION".into(), session.value().to_string());
        environment.insert("BAGUA_WINDOW".into(), window.value().to_string());
        environment.insert("BAGUA_PANE".into(), id.value().to_string());
        let prepared = Program {
            executable: program.executable,
            arguments: program.arguments,
            cwd: cwd.clone(),
            environment,
        };
        if self.keeper.is_some() && self.socket.is_some() {
            if let Err(fault) = self.starting(id, (actor, request), prepared, size) {
                return self.started((actor, request), id, cwd, Err(fault));
            }
            return Ok(());
        }
        let result = self.spawn(&prepared, size);
        self.started((actor, request), id, cwd, result)
    }

    fn started(
        &mut self,
        receipt: (Id, u64),
        id: Id,
        cwd: String,
        result: Result<crate::keeper::Runner, protocol::wire::Fault>,
    ) -> Result<(), Failure> {
        let (actor, request) = receipt;
        match result {
            Ok(process) => {
                self.saved.insert(id, cwd);
                self.panes.get_mut(&id).unwrap().process = Some(process);
                self.world.observe(id, State::Running)?;
                self.emit(super::Event::Start(id));
                self.complete(actor, request, Ok(()))
            }
            Err(fault) => {
                self.panes.get_mut(&id).unwrap().fault = Some(fault.clone());
                self.world.observe(id, State::Failed)?;
                self.emit(super::Event::Fault(id));
                self.complete(actor, request, Err(fault))
            }
        }
    }

    fn spawn(
        &self,
        program: &Program,
        size: pty::Size,
    ) -> Result<crate::keeper::Runner, protocol::wire::Fault> {
        let environment: Vec<_> = program
            .environment
            .iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        let mut launch = pty::Launch::new(
            program.executable.clone().into(),
            program.cwd.clone().into(),
            radicula_process::Environment::new(environment),
            size,
        );
        launch.arguments = program.arguments.iter().map(Into::into).collect();
        pty::Process::spawn(launch)
            .map(crate::keeper::Runner::Direct)
            .map_err(super::effects::fault)
    }

    fn status(&mut self, actor: Id, request: u64) -> Result<(), Failure> {
        let state = protocol::wire::Diagnostics {
            instance: self.instance,
            clients: self.clients.len() as u32,
            sessions: self.world.snapshot().sessions().count() as u32,
            panes: self.panes.len() as u32,
            draining: self.draining,
            isolated: self.isolated,
            telemetry: Some(Box::new(self.telemetry())),
        };
        self.reply(actor, request, Ok(Status::Admitted))?;
        self.deliver(actor, Message::Status { request, state })?;
        self.complete(actor, request, Ok(()))
    }

    fn drain(
        &mut self,
        actor: Id,
        request: u64,
        policy: Option<protocol::wire::Policy>,
    ) -> Result<(), Failure> {
        if !self.launches.is_empty() {
            return Err(Failure::Pending);
        }
        let mut handoff = false;
        if policy == Some(protocol::wire::Policy::Retain)
            && let Some(socket) = &self.socket
        {
            let expires = crate::manifest::now().saturating_add(crate::manifest::TTL);
            let mut leaves = std::collections::BTreeMap::new();
            for (id, pane) in &self.panes {
                let keeper = pane
                    .process
                    .as_ref()
                    .and_then(crate::keeper::Runner::record);
                let cwd = self.saved.get(id).cloned();
                if cwd.is_some() || keeper.is_some() {
                    leaves.insert(*id, workspace::Leaf { cwd, keeper });
                }
            }
            let manifest =
                workspace::Manifest::capture(&self.world, self.instance, expires, &leaves);
            crate::manifest::save(socket, &manifest).map_err(|_| Failure::Native)?;
            for pane in self.panes.values_mut() {
                if matches!(pane.process, Some(crate::keeper::Runner::Kept(_))) {
                    pane.process = None;
                    handoff = true;
                }
            }
        }
        self.draining = true;
        let phase = if handoff {
            protocol::wire::Lifecycle::Handoff
        } else {
            protocol::wire::Lifecycle::Restarting
        };
        let peers: Vec<Id> = self.clients.keys().copied().collect();
        for peer in peers {
            if peer != actor {
                let _ = self.deliver(peer, Message::Lifecycle(phase));
            }
        }
        self.shutdown(actor, request)
    }

    fn inspect(&mut self, actor: Id, request: u64, pane: Id) -> Result<(), Failure> {
        self.world.watch(actor, Target::Pane(pane))?;
        let client = self.clients.get_mut(&actor).unwrap();
        if client.wanted.contains_key(&pane) {
            return Err(Failure::Pending);
        }
        if client.wanted.len() >= super::PANES {
            return Err(Failure::Capacity);
        }
        client.wanted.insert(pane, request);
        self.reply(actor, request, Ok(Status::Admitted))
    }

    fn subscribe(&mut self, actor: Id, request: u64, target: Target) -> Result<(), Failure> {
        self.world.watch(actor, target)?;
        let client = self.clients.get_mut(&actor).unwrap();
        client.watches.subscribe(target)?;
        client.seen.clear();
        client.catalog = u64::MAX;
        self.reply(actor, request, Ok(Status::Admitted))?;
        self.deliver(
            actor,
            Message::Event(protocol::Event::Subscribed {
                request,
                target,
                revision: match target {
                    Target::Pane(id) => self.panes[&id].engine.revision(),
                    _ => terminal::Revision::new(self.world.revision()),
                },
            }),
        )?;
        self.complete(actor, request, Ok(()))?;
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        self.bindings(actor)?;
        Ok(())
    }

    pub(super) fn reply(
        &mut self,
        actor: Id,
        request: u64,
        result: Result<Status, Failure>,
    ) -> Result<(), Failure> {
        self.deliver(actor, Message::Reply(Reply { request, result }))
    }

    pub(super) fn complete(
        &mut self,
        actor: Id,
        request: u64,
        result: Result<(), Fault>,
    ) -> Result<(), Failure> {
        self.deliver(actor, Message::Finished { request, result })
    }

    pub(super) fn deliver(&mut self, actor: Id, message: Message) -> Result<(), Failure> {
        let Some(client) = self.clients.get_mut(&actor) else {
            return Ok(());
        };
        let started = std::time::Instant::now();
        let outcome = client.push(message);
        self.telemetry
            .ipc
            .encode
            .record(super::metrics::micros(started.elapsed()));
        self.telemetry.ipc.peak = self.telemetry.ipc.peak.max(client.queued() as u64);
        if outcome.is_err() {
            self.telemetry.ipc.drops = self.telemetry.ipc.drops.saturating_add(1);
            self.disconnect(actor)?;
        }
        Ok(())
    }
}

fn reserved(key: &str) -> bool {
    const NAMES: [&str; 4] = [
        "BAGUA_SOCKET",
        "BAGUA_SESSION",
        "BAGUA_WINDOW",
        "BAGUA_PANE",
    ];
    NAMES.iter().any(|name| {
        if cfg!(windows) {
            key.eq_ignore_ascii_case(name)
        } else {
            key == *name
        }
    })
}
