mod controls;
mod feedback;
mod foreground;
mod history;
mod install;
pub(super) mod preferences;
mod process;
mod timing;
mod validate;

use protocol::{Failure, wire::Message};
use std::collections::BTreeMap;
use terminal::{Extent, Point};
use workspace::{Id, Placement, Session, Snapshot};

pub struct App {
    pub(crate) mounts: crate::mount::Mounts,
    pub(crate) links: Option<crate::links::Picker>,
    pub(super) actor: Id,
    pub(super) session: Id,
    pub(super) catalog: Option<Snapshot>,
    screens: BTreeMap<Id, install::View>,
    pub(super) viewport: Extent,
    pub(super) ceiling: Option<workspace::Geometry>,
    pub(super) offset: Point,
    pub(super) selection: Option<crate::select::Selection>,
    pub(super) clipboard: String,
    pub(super) notice: String,
    pub(super) urgent: bool,
    pub(super) drift: bool,
    pub(super) isolated: bool,
    pub(super) qualified: bool,
    pub(super) reconnecting: bool,
    pub(super) expires: Option<std::time::Instant>,
    pub(super) recovering: bool,
    pub(super) done: bool,
    pub(super) dirty: bool,
    faults: BTreeMap<Id, protocol::wire::Fault>,
    past: history::Past,
    pub(super) mouse: crate::Mouse,
    pub(super) copying: crate::Clipboard,
    pub(super) pointer: Option<crate::mouse::Pointer>,
    pub(super) copies: crate::select::Copies,
    pub(super) decor: crate::Decor,
    pub(super) clock: String,
    pub(super) date: String,
    pub(super) now: std::time::Instant,
    pub(super) next: Option<std::time::Instant>,
    pub(super) leader: Option<String>,
    pub(super) records: BTreeMap<Id, foreground::Record>,
}

impl App {
    pub fn new(actor: Id, session: Id, viewport: Extent) -> Self {
        Self {
            mounts: Default::default(),
            links: None,
            actor,
            session,
            viewport: bounded(viewport),
            ceiling: None,
            catalog: None,
            screens: BTreeMap::new(),
            offset: Point::default(),
            selection: None,
            clipboard: String::new(),
            notice: "Ready".into(),
            urgent: false,
            drift: false,
            isolated: false,
            qualified: false,
            reconnecting: false,
            expires: Some(std::time::Instant::now() + std::time::Duration::from_secs(2)),
            recovering: false,
            done: false,
            dirty: true,
            faults: BTreeMap::new(),
            past: history::Past::default(),
            mouse: crate::Mouse::default(),
            copying: crate::Clipboard::default(),
            pointer: None,
            copies: crate::select::Copies::default(),
            decor: crate::Decor::default(),
            clock: "--:--".into(),
            date: "-- --".into(),
            now: std::time::Instant::now(),
            next: None,
            leader: None,
            records: BTreeMap::new(),
        }
    }

    pub fn actor(&self) -> Id {
        self.actor
    }
    pub fn target(&self) -> Id {
        self.session
    }
    pub fn done(&self) -> bool {
        self.done
    }
    pub fn dirty(&self) -> bool {
        self.dirty
    }
    pub fn clean(&mut self) {
        self.dirty = false;
    }
    pub fn drift(&mut self, value: bool) {
        if self.drift != value {
            self.drift = value;
            self.dirty = true;
        }
    }
    pub fn drifted(&self) -> bool {
        self.drift
    }
    pub fn session(&self) -> Option<&Session> {
        self.catalog
            .as_ref()?
            .sessions()
            .find(|session| session.id() == self.session)
    }
    pub fn controller(&self) -> bool {
        self.session()
            .is_some_and(|s| s.controller() == Some(self.actor))
    }
    pub fn revision(&self) -> Option<u64> {
        self.catalog.as_ref().map(Snapshot::revision)
    }

    pub fn focus(&self) -> Option<Id> {
        let session = self.session()?;
        session
            .windows()
            .find(|w| Some(w.id()) == session.selected())
            .map(|w| w.focus())
    }
    pub fn placements(&self) -> Result<Vec<Placement>, Failure> {
        let Some(session) = self.session() else {
            return Ok(Vec::new());
        };
        let Some(window) = session
            .windows()
            .find(|w| Some(w.id()) == session.selected())
        else {
            return Ok(Vec::new());
        };
        Ok(window.placements(session.canvas())?)
    }

    pub fn resize(&mut self, extent: Extent) {
        self.viewport = bounded(extent);
        let geometry = self.geometry();
        if let Some(ceiling) = self.ceiling
            && (ceiling.columns() != geometry.columns() || geometry.rows() >= ceiling.rows())
        {
            self.ceiling = None;
        }
        self.clamp();
        self.dirty = true;
    }

    pub fn accept(&mut self, message: Message) -> Result<(), Failure> {
        match message {
            Message::Binding(state) => self.binding(state),
            Message::History { request, state } => self.past(request, state)?,
            Message::Catalog(snapshot) => self.catalog(snapshot)?,
            Message::Screen { pane, state } => self.install(pane, state)?,
            Message::Patch { pane, state } => self.patch(pane, state)?,
            Message::Reply(reply) => {
                if let Err(error) = reply.result {
                    self.refusal(reply.request, error.code(), error.message());
                }
            }
            Message::Finished { request, result } => match result {
                Ok(()) => self.finished(request),
                Err(fault) => self.refusal(request, &fault.code, &fault.message),
            },
            Message::Process {
                pane,
                exited: true,
                code,
                signal,
                ..
            } => {
                self.records.remove(&pane);
                self.status(format!(
                    "pane {} exited: code={code:?} signal={signal:?}",
                    pane.value()
                ));
            }
            Message::Process {
                pane,
                fault: Some(fault),
                ..
            } => {
                self.process(pane, fault);
            }
            Message::Lifecycle(state) => {
                let text = match state {
                    protocol::wire::Lifecycle::Quiescing => "Host quiescing",
                    protocol::wire::Lifecycle::Restarting => "Host restarting; reconnecting...",
                    protocol::wire::Lifecycle::Handoff => "Host handing off; reconnecting...",
                };
                self.status(text);
            }
            Message::Hello { .. } => return Err(Failure::Version),
            _ => {}
        }
        Ok(())
    }

    pub fn catalog(&mut self, snapshot: Snapshot) -> Result<(), Failure> {
        let focus = self.focus();
        let prior = self.past.target().and_then(|pane| {
            let item = self
                .placements()
                .ok()?
                .into_iter()
                .find(|p| p.pane == pane)?;
            Extent::new(item.rect.geometry.columns(), item.rect.geometry.rows())
        });
        validate::catalog(&snapshot)?;
        if self
            .catalog
            .as_ref()
            .is_some_and(|current| current.revision() > snapshot.revision())
        {
            return Ok(());
        }
        let Some(session) = snapshot
            .sessions()
            .find(|session| session.id() == self.session)
        else {
            self.done = true;
            self.ceiling = None;
            self.screens.clear();
            self.records.clear();
            self.faults.clear();
            self.cancel();
            self.live();
            self.catalog = Some(snapshot);
            return Ok(());
        };
        if session.viewport(self.actor).is_none() {
            self.done = true;
        }
        self.reconcile(session);
        let mut extents = BTreeMap::new();
        for window in session.windows() {
            for placement in window.placements(session.canvas())? {
                let size = placement.rect.geometry;
                extents.insert(
                    placement.pane,
                    Extent::new(size.columns(), size.rows()).unwrap(),
                );
            }
        }
        self.screens.retain(|id, view| {
            let Some(extent) = extents.get(id) else {
                return false;
            };
            view.resize(*extent);
            true
        });
        self.prune(&extents);
        self.faults.retain(|id, _| extents.contains_key(id));
        self.catalog = Some(snapshot);
        self.visible()?;
        self.retain();
        self.pointer();
        self.clamp();
        if focus != self.focus() {
            self.unlink();
            if self.past.active() || self.selection.is_some() {
                self.live();
            }
        }
        if let Some(view) = &self.past.view
            && extents.get(&view.scope.pane) != Some(&view.screen.extent)
        {
            self.live();
        }
        if let Some(pane) = self.past.target()
            && extents.get(&pane).copied() != prior
        {
            self.live();
        }
        if let Some(selection) = &self.selection
            && extents.get(&selection.pane) != Some(&selection.screen.extent)
        {
            self.selection = None;
        }
        self.dirty = true;
        Ok(())
    }

    fn reconcile(&mut self, session: &Session) {
        let Some(ceiling) = self.ceiling else {
            return;
        };
        if session.controller() != Some(self.actor)
            || !matches!(session.sizing(), workspace::Sizing::Automatic(_))
        {
            self.ceiling = None;
            return;
        }
        let current = session.geometry();
        if ceiling.columns() != current.columns() || current.rows() > ceiling.rows() {
            self.ceiling = None;
        }
    }
}

fn bounded(extent: Extent) -> Extent {
    Extent::new(extent.width().clamp(2, 512), extent.height().min(255)).unwrap()
}
