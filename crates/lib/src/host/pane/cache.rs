use super::{Arc, Baseline, Cached, Failure, Id, Instant, Message, Pane, Revision, wire};
use crate::host::metrics;
impl Pane {
    pub fn prepare(&mut self, id: Id, telemetry: &mut wire::Telemetry) -> Result<(), Failure> {
        let now = self.engine.revision();
        if self
            .cached
            .as_ref()
            .is_some_and(|item| item.revision == now)
        {
            return Ok(());
        }
        let started = Instant::now();
        let snapshot = self.engine.frame();
        let patch = self.delta(&snapshot);
        let change = metrics::Change::new(self.baseline.as_ref(), patch.as_ref());
        let full = patch.is_none().then(|| self.screen(&snapshot));
        telemetry
            .terminal
            .snapshot
            .record(metrics::micros(started.elapsed()));
        let started = Instant::now();
        let (base, patch) = match patch {
            Some(state) => {
                let base = state.base;
                let encoded = wire::encode(&Message::Patch { pane: id, state }, wire::FRAME)?;
                (Some(base), Some(Arc::from(encoded)))
            }
            None => (None, None),
        };
        let screen = match full {
            Some(state) => {
                let encoded = wire::encode(&Message::Screen { pane: id, state }, wire::FRAME)?;
                Some(Arc::from(encoded))
            }
            None => None,
        };
        telemetry
            .ipc
            .frame
            .record(metrics::micros(started.elapsed()));
        self.engine.settle();
        self.baseline = Some(Baseline {
            revision: now,
            extent: snapshot.extent(),
            cursor: snapshot.cursor().position,
            alternate: snapshot.modes().alternate,
            links: snapshot.links(),
        });
        self.cached = Some(Cached {
            revision: now,
            base,
            change,
            patch,
            screen,
        });
        Ok(())
    }

    pub fn change(&self, seen: Option<Revision>) -> metrics::Change {
        if let Some(item) = &self.cached
            && item.matching(seen).is_some()
        {
            return item.change;
        }
        metrics::Change::Screen(self.engine.extent().height())
    }
}
