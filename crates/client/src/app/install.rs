use super::{App, validate};
use protocol::{Failure, Frame, Packet, Replica, wire::Screen};
use terminal::Extent;
use workspace::{Id, Target};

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
            .flat_map(|s| s.windows())
            .flat_map(|w| w.panes())
            .map(|pane| pane.id())
            .filter(|id| self.admitted(*id).is_none())
            .collect()
    }

    pub(super) fn install(&mut self, pane: Id, screen: Screen) -> Result<(), Failure> {
        validate::screen(&screen)?;
        let Some(session) = self.session() else {
            return Ok(());
        };
        let Some(window) = session
            .windows()
            .find(|w| w.panes().any(|p| p.id() == pane))
        else {
            return Ok(());
        };
        let expected = window
            .placements(session.canvas())?
            .into_iter()
            .find(|p| p.pane == pane)
            .map(|p| p.rect.geometry);
        let Some(size) = expected else { return Ok(()) };
        if (size.columns(), size.rows()) != (screen.extent.width(), screen.extent.height()) {
            return Ok(());
        }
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
        self.dirty = true;
        Ok(())
    }
}
