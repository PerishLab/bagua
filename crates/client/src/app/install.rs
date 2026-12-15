use super::{App, validate};
use protocol::{
    Failure, Frame, Packet, Replica, Update,
    wire::{Patch, Screen, Span},
};
use std::{cell::RefCell, sync::Arc};
use terminal::{Cell, Extent};
use workspace::{Geometry, Id, Target};

pub(super) struct View {
    replica: Replica<Screen>,
    current: bool,
    cache: RefCell<Vec<Option<Arc<str>>>>,
}

impl View {
    pub(super) fn resize(&mut self, extent: Extent) {
        self.current &= self.picture().is_some_and(|screen| screen.extent == extent);
    }

    pub(super) fn screen(&self) -> Option<&Screen> {
        self.picture().filter(|_| self.current)
    }

    pub(super) fn picture(&self) -> Option<&Screen> {
        self.replica.state()
    }

    fn clear(&self) {
        self.cache.borrow_mut().clear();
    }

    fn invalidate(&self, spans: &[Span]) {
        let mut cache = self.cache.borrow_mut();
        for span in spans {
            if let Some(slot) = cache.get_mut(usize::from(span.row)) {
                *slot = None;
            }
        }
    }

    fn row(
        &self,
        index: usize,
        encode: impl FnOnce(&[Cell], &[String]) -> String,
    ) -> Option<Arc<str>> {
        let screen = self.picture()?;
        let width = usize::from(screen.extent.width());
        let height = usize::from(screen.extent.height());
        if index >= height {
            return None;
        }
        let mut cache = self.cache.borrow_mut();
        if cache.len() != height {
            cache.clear();
            cache.resize(height, None);
        }
        if let Some(encoded) = &cache[index] {
            return Some(Arc::clone(encoded));
        }
        let slice = screen.cells.get(index * width..(index + 1) * width)?;
        let encoded: Arc<str> = encode(slice, &screen.links).into();
        cache[index] = Some(Arc::clone(&encoded));
        Some(encoded)
    }
}

impl App {
    pub fn screen(&self, pane: Id) -> Option<&Screen> {
        if let Some(selection) = &self.selection
            && selection.pane == pane
        {
            return Some(&selection.screen);
        }
        if let Some(view) = self.history(pane) {
            return Some(&view.screen);
        }
        self.admitted(pane)
    }

    pub(crate) fn admitted(&self, pane: Id) -> Option<&Screen> {
        self.screens.get(&pane)?.screen()
    }

    pub(crate) fn painted(&self, pane: Id) -> Option<&Screen> {
        self.screen(pane)
            .or_else(|| self.screens.get(&pane)?.picture())
    }

    pub(crate) fn cached(
        &self,
        pane: Id,
        row: usize,
        encode: impl FnOnce(&[Cell], &[String]) -> String,
    ) -> Option<Arc<str>> {
        if self.selection.as_ref().is_some_and(|s| s.pane == pane) || self.history(pane).is_some() {
            return None;
        }
        self.screens.get(&pane)?.row(row, encode)
    }

    pub fn missing(&self) -> Vec<Id> {
        self.session()
            .into_iter()
            .flat_map(|s| s.windows().filter(move |w| Some(w.id()) == s.selected()))
            .flat_map(|w| w.panes())
            .map(|pane| pane.id())
            .filter(|id| self.admitted(*id).is_none())
            .collect()
    }

    fn shown(&self, pane: Id) -> bool {
        self.session()
            .and_then(|session| {
                session
                    .windows()
                    .find(|window| Some(window.id()) == session.selected())
            })
            .is_some_and(|window| window.panes().any(|item| item.id() == pane))
    }

    fn expected(&self, pane: Id) -> Result<Option<Geometry>, Failure> {
        let Some(session) = self.session() else {
            return Ok(None);
        };
        let Some(window) = session
            .windows()
            .find(|w| w.panes().any(|p| p.id() == pane))
        else {
            return Ok(None);
        };
        Ok(window
            .placements(session.canvas())?
            .into_iter()
            .find(|p| p.pane == pane)
            .map(|p| p.rect.geometry))
    }

    pub(super) fn install(&mut self, pane: Id, screen: Screen) -> Result<(), Failure> {
        validate::screen(&screen)?;
        let Some(size) = self.expected(pane)? else {
            return Ok(());
        };
        if (size.columns(), size.rows()) != (screen.extent.width(), screen.extent.height()) {
            return Ok(());
        }
        let visible = self.shown(pane);
        let view = self.screens.entry(pane).or_insert_with(|| View {
            replica: Replica::new(Target::Pane(pane)),
            current: false,
            cache: RefCell::new(Vec::new()),
        });
        if view
            .replica
            .revision()
            .is_some_and(|revision| revision >= screen.revision)
        {
            return Ok(());
        }
        view.replica.apply(
            Packet::<_, ()>::Snapshot(Frame::snapshot(Target::Pane(pane), screen)),
            |_, ()| Err(Failure::Baseline),
        )?;
        view.clear();
        view.current = true;
        if visible {
            self.dirty = true;
        }
        Ok(())
    }

    pub(super) fn patch(&mut self, pane: Id, state: Patch) -> Result<(), Failure> {
        validate::patch(&state)?;
        let Some(size) = self.expected(pane)? else {
            return Ok(());
        };
        if (size.columns(), size.rows()) != (state.extent.width(), state.extent.height()) {
            return Ok(());
        }
        let visible = self.shown(pane);
        let Some(view) = self.screens.get_mut(&pane) else {
            return Ok(());
        };
        if !view.current {
            return Ok(());
        }
        if view
            .replica
            .revision()
            .is_some_and(|revision| revision >= state.revision)
        {
            return Ok(());
        }
        if view.replica.revision() != Some(state.base) {
            view.current = false;
            return Ok(());
        }
        let visual = !state.rows.is_empty()
            || view.replica.state().is_none_or(|current| {
                current.cursor != state.cursor
                    || current.modes != state.modes
                    || current.wrapped != state.wrapped
            });
        let update = Update {
            target: Target::Pane(pane),
            base: Some(state.base),
            revision: state.revision,
        };
        view.replica.update(update, &state, |current, delta| {
            validate::apply(current, delta)?;
            delta.update(current)
        })?;
        view.invalidate(&state.rows);
        view.current = true;
        if visible && visual {
            self.dirty = true;
        }
        Ok(())
    }
}
