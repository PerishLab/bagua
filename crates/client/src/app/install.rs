use super::{App, validate};
use protocol::{
    Failure, Frame, Packet, Replica, Update,
    wire::{Patch, Screen},
};
use terminal::Extent;
use workspace::{Geometry, Id, Target};

pub(super) struct View {
    replica: Replica<Screen>,
    current: bool,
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
        view.replica.apply(
            Packet::Delta {
                update,
                change: state,
            },
            |current, delta| {
                let next = delta.apply(current)?;
                validate::screen(&next)?;
                Ok(next)
            },
        )?;
        view.current = true;
        if visible && visual {
            self.dirty = true;
        }
        Ok(())
    }
}
