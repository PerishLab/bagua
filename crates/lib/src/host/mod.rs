mod action;
mod client;
pub(crate) mod effects;
pub(crate) mod foreground;
mod history;
mod input;
mod metrics;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use action::mount;
mod pane;
mod publish;
mod wait;

use client::Client;
use pane::Pane;
use protocol::{Failure, Request};
use std::collections::BTreeMap;
use workspace::{Id, World};

pub const CLIENTS: usize = 32;
pub const PANES: usize = 32;
pub const CELLS: usize = 262_144;
pub const COLUMNS: u16 = 256;
pub const ROWS: u16 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Connect(Id),
    Disconnect(Id),
    Start(Id),
    Eof(Id),
    Exit(Id, pty::Exit),
    Release(Id),
    Retire(Id),
    Fault(Id),
    Cleanup(Id),
}

#[derive(Default)]
pub struct Host {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    mounts: mount::Mounts,
    world: World,
    layout: u64,
    foreground: BTreeMap<Id, foreground::Pending>,
    launches: BTreeMap<Id, action::launch::Launch>,
    telemetry: protocol::wire::Telemetry,
    tracker: metrics::Tracker,
    panes: BTreeMap<Id, Pane>,
    clients: BTreeMap<Id, Client>,
    next: u64,
    closing: Vec<effects::Closing>,
    stopping: Option<(Id, u64)>,
    finished: bool,
    turn: usize,
    publishing: bool,
    scope: [u8; 16],
    instance: [u8; 16],
    witness: Option<protocol::wire::Witness>,
    isolated: bool,
    draining: bool,
    saved: BTreeMap<Id, String>,
    shell: Option<protocol::wire::Program>,
    launch: bool,
    history: crate::config::History,
    identity: Option<protocol::wire::Image>,
    socket: Option<std::path::PathBuf>,
    keeper: Option<std::path::PathBuf>,
    observer: Option<Box<dyn FnMut(Event) + Send>>,
}

impl Host {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn configured(scope: [u8; 16], history: crate::config::History) -> Result<Self, Failure> {
        history.check()?;
        Ok(Self {
            scope,
            history,
            ..Self::default()
        })
    }

    pub fn identified(
        scope: [u8; 16],
        history: crate::config::History,
        identity: Option<protocol::wire::Image>,
    ) -> Result<Self, Failure> {
        if identity.is_some_and(|image| image.inode == 0) {
            return Err(Failure::Payload);
        }
        let mut host = Self::configured(scope, history)?;
        host.identity = identity;
        host.instance = scope;
        host.witness = Some(protocol::wire::Witness::current(env!("CARGO_PKG_VERSION")));
        Ok(host.isolated(client::isolated()?))
    }

    pub fn baseline(&mut self, program: protocol::wire::Program, launch: bool) {
        self.shell = Some(program);
        self.launch = launch;
    }

    pub fn isolated(mut self, value: bool) -> Self {
        self.isolated = value;
        self
    }

    pub fn instanced(mut self, instance: [u8; 16]) -> Self {
        self.instance = instance;
        self
    }

    pub fn witnessed(mut self, witness: protocol::wire::Witness) -> Self {
        self.witness = Some(witness);
        self
    }

    pub fn restore(&mut self, manifest: &workspace::Manifest, now: u64) -> Result<(), Failure> {
        let (world, leaves) = manifest.restore(now)?;
        self.world = world;
        self.layout = self.world.revision();
        self.saved.clear();
        let places: Vec<_> = self
            .world
            .snapshot()
            .sessions()
            .flat_map(|session| {
                let canvas = session.canvas();
                session
                    .windows()
                    .map(move |window| window.placements(canvas))
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect();
        for place in places {
            let extent =
                terminal::Extent::new(place.rect.geometry.columns(), place.rect.geometry.rows())
                    .ok_or(Failure::Payload)?;
            let mut pane = Pane::new(extent, self.history)?;
            if let Some(leaf) = leaves.get(&place.pane) {
                self.attach(place.pane, leaf, &mut pane)?;
            }
            self.panes.insert(place.pane, pane);
        }
        let _ = self.geometry()?;
        Ok(())
    }

    fn attach(&mut self, id: Id, leaf: &workspace::Leaf, pane: &mut Pane) -> Result<(), Failure> {
        if let Some(cwd) = &leaf.cwd {
            self.saved.insert(id, cwd.clone());
        }
        let Some(kept) = &leaf.keeper else {
            return Ok(());
        };
        let timeout = std::time::Duration::from_secs(2);
        if let Ok(client) =
            crate::keeper::Client::attach(std::path::Path::new(&kept.path), kept.instance, timeout)
        {
            if client.status().exit.is_none() {
                pane.aligned = false;
            }
            pane.process = Some(crate::keeper::Runner::Kept(client));
            self.world.observe(id, workspace::State::Running)?;
        }
        Ok(())
    }

    pub fn bound(mut self, socket: std::path::PathBuf) -> Self {
        self.socket = Some(socket);
        self
    }

    pub fn keeper(&mut self, executable: std::path::PathBuf) {
        self.keeper = Some(executable);
    }

    pub fn events(&mut self, observer: impl FnMut(Event) + Send + 'static) {
        self.observer = Some(Box::new(observer));
    }

    fn emit(&mut self, event: Event) {
        if let Some(observer) = &mut self.observer {
            observer(event);
        }
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(crate) fn peer(&mut self, pid: u32) -> Result<Id, Failure> {
        let actor = self.connect()?;
        self.clients.get_mut(&actor).unwrap().pid = Some(pid);
        Ok(actor)
    }

    pub fn connect(&mut self) -> Result<Id, Failure> {
        if self.clients.len() >= CLIENTS || self.stopping.is_some() {
            return Err(Failure::Capacity);
        }
        self.next = self
            .next
            .checked_add(1)
            .filter(|next| *next < u64::MAX)
            .ok_or(Failure::Capacity)?;
        let id = Id::new(self.next).ok_or(Failure::Identity)?;
        self.clients.insert(id, Client::new(id, self)?);
        self.emit(Event::Connect(id));
        Ok(id)
    }

    pub fn disconnect(&mut self, id: Id) -> Result<(), Failure> {
        if self.clients.remove(&id).is_some() {
            self.emit(Event::Disconnect(id));
        }
        self.world.disconnect(id)?;
        Ok(())
    }

    pub fn submit(&mut self, actor: Id, request: Request) -> Result<(), Failure> {
        let client = self.clients.get_mut(&actor).ok_or(Failure::Identity)?;
        client.room()?;
        let id = request.id;
        let result = if id <= client.last {
            Err(Failure::Identity)
        } else {
            client.last = id;
            self.apply(actor, request)
        };
        if let Err(error) = result {
            self.reply(actor, id, Err(error))?;
        }
        Ok(())
    }

    pub fn tick(&mut self) -> Result<(), Failure> {
        let started = std::time::Instant::now();
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        self.refresh()?;
        self.launches()?;
        self.budget();
        self.pump()?;
        self.contexts()?;
        self.settle()?;
        self.publish()?;
        let revision = self.world.revision();
        self.reap()?;
        self.publishing |= revision != self.world.revision();
        self.telemetry.host.ticks = self.telemetry.host.ticks.saturating_add(1);
        self.telemetry
            .host
            .tick
            .record(metrics::micros(started.elapsed()));
        Ok(())
    }

    pub fn stopped(&self) -> bool {
        self.stopping.is_some()
            && self.launches.is_empty()
            && self.panes.values().all(|pane| pane.process.is_none())
    }

    pub fn outcome(&self) -> Result<(), protocol::wire::Fault> {
        if !self.stopped() {
            return Err(Failure::Pending.into());
        }
        self.panes
            .values()
            .find_map(|pane| pane.cleanup.clone())
            .map_or(Ok(()), Err)
    }

    pub fn pending(&self, actor: Id) -> bool {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if self.mounts.pending(actor) {
            return true;
        }
        let process = self.launches.values().any(|launch| launch.actor == actor)
            || self.foreground.values().any(|query| query.actor == actor)
            || self.closing.iter().any(|item| item.actor == actor);
        let presentation = self
            .clients
            .get(&actor)
            .is_some_and(|client| !client.wanted.is_empty() || client.history.is_some());
        process || presentation || self.panes.values().any(|pane| pane.pending(actor))
    }

    pub fn output(&mut self, actor: Id) -> Option<&[u8]> {
        self.clients.get_mut(&actor)?.output()
    }

    pub fn consume(&mut self, actor: Id, count: usize) {
        if let Some(client) = self.clients.get_mut(&actor)
            && client.consume(count)
        {
            self.telemetry.ipc.partials = self.telemetry.ipc.partials.saturating_add(1);
        }
    }

    pub fn idle(&self, actor: Id) -> bool {
        self.clients.get(&actor).is_none_or(Client::idle)
    }

    pub fn connected(&self, actor: Id) -> bool {
        self.clients.contains_key(&actor)
    }

    pub fn terminate(&mut self) -> Result<(), Failure> {
        if self.stopping.is_none() {
            self.shutdown(Id::new(u64::MAX).unwrap(), 0)?;
        }
        Ok(())
    }
}
