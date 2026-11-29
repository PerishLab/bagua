mod reader;
use crate::App;
use protocol::{
    Command, Failure,
    wire::mount::{Action, Binding, Page, Scope},
};
use reader::Reader;
use std::collections::BTreeMap;
use workspace::Id;

#[derive(Default)]
pub(crate) struct Mounts {
    instance: Option<[u8; 16]>,
    bindings: BTreeMap<Id, Binding>,
    reader: Option<Reader>,
}

impl App {
    pub fn instance(&mut self, instance: Option<[u8; 16]>) {
        self.mounts = Mounts {
            instance,
            ..Mounts::default()
        };
    }

    pub(crate) fn binding(&mut self, binding: Binding) {
        let pane = binding.scope.pane;
        if Some(binding.scope.instance) != self.mounts.instance
            || !self.session().is_some_and(|session| {
                session
                    .windows()
                    .any(|window| window.panes().any(|p| p.id() == pane))
            })
        {
            return;
        }
        if self
            .mounts
            .bindings
            .get(&pane)
            .is_some_and(|old| old.scope.generation > binding.scope.generation)
        {
            return;
        }
        if let Some(reader) = &mut self.mounts.reader
            && reader.scope.pane == pane
            && reader.scope != binding.scope
        {
            reader.invalidate();
        }
        self.mounts.bindings.insert(pane, binding);
        self.dirty = true;
    }

    pub(crate) fn prune(&mut self, panes: &BTreeMap<Id, terminal::Extent>) {
        self.mounts.bindings.retain(|id, _| panes.contains_key(id));
        if self
            .mounts
            .reader
            .as_ref()
            .is_some_and(|r| !panes.contains_key(&r.scope.pane))
        {
            self.mounts.reader = None;
        }
    }

    pub(crate) fn summary(&self, pane: Id) -> Option<String> {
        let binding = self.mounts.bindings.get(&pane)?;
        let source = binding.source.as_ref()?;
        let session: String = source.origin.session.chars().take(12).collect();
        let suffix = if session == source.origin.session {
            ""
        } else {
            "…"
        };
        let stamp = binding.confirmed.map_or_else(
            || "pending".into(),
            |t| {
                format!(
                    "confirmed {:02}:{:02}:{:02}Z",
                    t / 3600 % 24,
                    t / 60 % 60,
                    t % 60
                )
            },
        );
        let summary = binding.error.as_ref().unwrap_or(&binding.summary);
        Some(format!(
            "Selected session {session}{suffix} · {} · {} · {stamp}",
            source.provider, summary
        ))
    }

    pub(crate) fn browse(&mut self, pane: Id) -> Result<(), Failure> {
        let scope = self
            .mounts
            .bindings
            .get(&pane)
            .filter(|b| b.source.is_some())
            .map(|b| b.scope.clone());
        let Some(scope) = scope else {
            self.status("No selected session for this pane");
            return Ok(());
        };
        self.cancel();
        self.live();
        self.mounts.reader = Some(Reader::new(scope));
        self.dirty = true;
        Ok(())
    }

    pub(crate) fn visible(&mut self) -> Result<(), Failure> {
        if let Some(pane) = self.reading()
            && !self.placements()?.iter().any(|p| p.pane == pane)
        {
            self.mounts.reader = None;
        }
        Ok(())
    }

    pub fn reading(&self) -> Option<Id> {
        self.mounts.reader.as_ref().map(|r| r.scope.pane)
    }

    pub fn query(&self) -> Option<Command> {
        let reader = self.mounts.reader.as_ref()?;
        reader.needs().then(|| Command::Mount {
            scope: reader.scope.clone(),
            action: Action::Read(reader.location()),
        })
    }

    pub fn requested(&mut self, request: u64) {
        if let Some(reader) = &mut self.mounts.reader {
            reader.request = Some(request);
        }
    }

    pub fn page(&mut self, request: u64, scope: Scope, state: Page) -> Result<(), Failure> {
        let Some(reader) = self
            .mounts
            .reader
            .as_mut()
            .filter(|r| r.request == Some(request))
        else {
            return Ok(());
        };
        if reader.scope != scope || !state.valid() {
            return Err(Failure::Payload);
        }
        reader.install(state, self.now);
        self.dirty = true;
        Ok(())
    }

    pub fn failed(&mut self, request: u64, reason: &str) {
        if let Some(reader) = self
            .mounts
            .reader
            .as_mut()
            .filter(|r| r.request == Some(request))
        {
            reader.failed(reason);
            self.dirty = true;
        }
    }

    pub fn navigate(&mut self, key: crossterm::event::KeyCode) {
        if key == crossterm::event::KeyCode::Char('i')
            && let Some(pane) = self.reading()
            && let Some(binding) = self.mounts.bindings.get(&pane)
        {
            if let Some(source) = &binding.source {
                self.status(format!(
                    "Selected session {}/{}/{} · {} · last confirmed (Unix seconds) {}",
                    source.origin.runtime,
                    source.origin.namespace,
                    source.origin.session,
                    source.provider,
                    binding
                        .confirmed
                        .map_or_else(|| "pending".into(), |t| t.to_string())
                ));
            }
            return;
        }
        if let Some(reader) = &mut self.mounts.reader {
            if !reader.key(key) {
                self.mounts.reader = None;
            }
            self.dirty = true;
        }
    }

    pub(crate) fn overlay(&self, place: workspace::Placement, y: u16) -> Option<(String, bool)> {
        let reader = self
            .mounts
            .reader
            .as_ref()
            .filter(|r| r.scope.pane == place.pane)?;
        Some(reader.line(place.rect.geometry, y, self.now))
    }

    pub(crate) fn choose(&mut self, place: workspace::Placement, y: u16) {
        if let Some(reader) = &mut self.mounts.reader {
            reader.click(place.rect.geometry, y);
            self.dirty = true;
        }
    }
}
