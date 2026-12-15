use super::App;
use protocol::{Failure, wire::Foreground};
use std::time::Instant;
use workspace::{Id, State};

pub(crate) struct Record {
    pub state: Option<Foreground>,
    pub at: Instant,
}

impl App {
    pub fn context(
        &mut self,
        pane: Id,
        state: Option<Foreground>,
        at: Instant,
    ) -> Result<(), Failure> {
        if let Some(state) = &state
            && (state.command.len() > 256 || state.cwd.len() > 4096)
        {
            return Err(Failure::Capacity);
        }
        if self.running(pane) {
            self.records.insert(pane, Record { state, at });
            self.dirty = true;
        }
        Ok(())
    }

    pub fn needing(&self) -> Vec<Id> {
        let header = self
            .decor
            .header
            .template
            .as_ref()
            .is_some_and(|t| t.metadata())
            || self.decor.header.components.iter().any(|c| {
                matches!(
                    c,
                    super::preferences::Component::Command | super::preferences::Component::Cwd
                )
            });
        let status = self
            .decor
            .status
            .layout
            .as_ref()
            .is_some_and(|layout| layout.lines.iter().any(|line| line.metadata()));
        if !(status || header && self.session().is_some_and(|s| s.header())) {
            return Vec::new();
        }
        let mut panes: Vec<Id> = self
            .placements()
            .unwrap_or_default()
            .into_iter()
            .map(|place| place.pane)
            .collect();
        if status {
            for pane in self
                .session()
                .into_iter()
                .flat_map(|session| session.windows())
                .take(32)
                .filter(|window| window.automatic())
                .map(workspace::Window::focus)
            {
                if !panes.contains(&pane) {
                    panes.push(pane);
                }
            }
        }
        panes
            .into_iter()
            .filter(|pane| self.running(*pane))
            .filter(|pane| {
                self.records.get(pane).is_none_or(|record| {
                    self.now.saturating_duration_since(record.at) >= self.decor.status.refresh
                })
            })
            .collect()
    }

    pub(crate) fn running(&self, pane: Id) -> bool {
        self.session()
            .into_iter()
            .flat_map(|s| s.windows())
            .flat_map(|w| w.panes())
            .any(|p| p.id() == pane && p.state() == State::Running)
    }

    pub(crate) fn retain(&mut self) {
        let ids: Vec<_> = self
            .records
            .keys()
            .copied()
            .filter(|id| !self.running(*id))
            .collect();
        for id in ids {
            self.records.remove(&id);
        }
    }

    pub fn observed(&self, pane: Id) -> Option<&Foreground> {
        if !self.running(pane) {
            return None;
        }
        let record = self.records.get(&pane)?;
        if self.now.saturating_duration_since(record.at)
            >= self.decor.status.refresh.saturating_mul(2)
        {
            return None;
        }
        record.state.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use crate::App;
    use protocol::wire::Foreground;
    use std::time::{Duration, Instant, UNIX_EPOCH};
    use workspace::{Geometry, Id, Operation, State, World};

    fn running() -> (App, World, Id) {
        let geometry = Geometry::new(80, 24).unwrap();
        let actor = Id::new(100).unwrap();
        let mut world = World::default();
        let created = world.create(geometry).unwrap();
        world
            .apply(
                actor,
                Operation::Join {
                    session: created.session,
                    viewport: geometry,
                },
            )
            .unwrap();
        world
            .apply(
                actor,
                Operation::Acquire {
                    session: created.session,
                    fixed: None,
                },
            )
            .unwrap();
        world.observe(created.pane, State::Running).unwrap();
        let mut app = App::new(
            actor,
            created.session,
            terminal::Extent::new(80, 24).unwrap(),
        );
        app.catalog(world.snapshot()).unwrap();
        (app, world, created.pane)
    }

    fn state() -> Foreground {
        Foreground {
            pid: 10,
            session: 10,
            started: 1,
            command: "sh".into(),
            cwd: "/safe/path".into(),
        }
    }

    #[test]
    fn fresh() {
        let (mut app, _, pane) = running();
        let now = Instant::now();
        app.tick(now, UNIX_EPOCH);
        assert!(app.observed(pane).is_none());
        app.context(pane, Some(state()), now).unwrap();
        assert_eq!(app.observed(pane).unwrap().cwd, "/safe/path");
        app.tick(now + Duration::from_secs(29), UNIX_EPOCH);
        assert!(app.observed(pane).is_some());
        app.tick(now + Duration::from_secs(30), UNIX_EPOCH);
        assert!(app.observed(pane).is_none());
    }

    #[test]
    fn stopped() {
        let (mut app, mut world, pane) = running();
        let now = Instant::now();
        app.tick(now, UNIX_EPOCH);
        app.context(pane, Some(state()), now).unwrap();
        world.observe(pane, State::Exited(Some(0))).unwrap();
        app.catalog(world.snapshot()).unwrap();
        app.retain();
        assert!(app.observed(pane).is_none());
    }
}
