mod caption;
mod navigation;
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
    pub fn host(&self) -> Option<[u8; 16]> {
        self.mounts.instance
    }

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
        {
            if reader.scope != binding.scope {
                reader.invalidate();
            } else if reader.provider.is_none() {
                reader.menu(&binding);
            }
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

    pub fn domain(&self) -> Option<&str> {
        self.mounts.reader.as_ref()?.provider.as_deref()
    }

    pub fn query(&self) -> Option<Command> {
        let reader = self.mounts.reader.as_ref()?;
        let name = reader.provider.as_ref()?;
        let source = self
            .mounts
            .bindings
            .get(&reader.scope.pane)?
            .source
            .as_ref()?;
        reader.needs().then(|| Command::Mount {
            scope: reader.scope.clone(),
            action: if name == &source.provider {
                Action::Read(reader.location())
            } else {
                Action::Query {
                    provider: name.clone(),
                    location: reader.location(),
                }
            },
        })
    }

    pub fn requested(&mut self, request: u64) {
        if let Some(reader) = &mut self.mounts.reader {
            reader.request = Some(request);
        }
    }

    pub fn page(
        &mut self,
        request: u64,
        target: (Scope, Option<String>),
        state: Page,
    ) -> Result<(), Failure> {
        let Some(reader) = self
            .mounts
            .reader
            .as_mut()
            .filter(|r| r.request == Some(request))
        else {
            return Ok(());
        };
        let provider = target.1.as_deref().or_else(|| {
            self.mounts
                .bindings
                .get(&target.0.pane)?
                .source
                .as_ref()
                .map(|s| s.provider.as_str())
        });
        if reader.scope != target.0 || provider != reader.provider.as_deref() || !state.valid() {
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

    pub(crate) fn overlay(&self, place: workspace::Placement, y: u16) -> Option<(String, bool)> {
        let reader = self
            .mounts
            .reader
            .as_ref()
            .filter(|r| r.scope.pane == place.pane)?;
        Some(reader.line(place.rect.geometry, y, self.now))
    }

    pub(crate) fn choose(&mut self, place: workspace::Placement, y: u16) {
        if self
            .mounts
            .reader
            .as_mut()
            .is_some_and(|r| r.click(place.rect.geometry, y))
        {
            self.navigate(crossterm::event::KeyCode::Enter);
        }
    }
}
