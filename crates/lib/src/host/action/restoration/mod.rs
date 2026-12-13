use super::{Host, Pane};
use crate::keeper::{Client, Runner};
use protocol::{
    Failure,
    wire::{Continuity, Restoration, Restored},
};
use std::{path::Path, time::Duration};
use workspace::{Id, Leaf, State};

#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod tests;

impl Host {
    pub(super) fn resume(
        &mut self,
        actor: Id,
        request: u64,
        previous: [u8; 16],
        claim: protocol::wire::Continuity,
    ) -> Result<(), Failure> {
        let record = self.restoration.as_ref().ok_or(Failure::Unavailable)?;
        if previous == self.instance
            || previous != record.previous
            || !record.sessions.contains(&claim)
        {
            return Err(Failure::Unavailable);
        }
        self.operation(
            actor,
            request,
            workspace::Operation::Acquire {
                session: claim.target,
                fixed: None,
            },
        )
    }

    pub fn restore(&mut self, manifest: &workspace::Manifest, now: u64) -> Result<(), Failure> {
        let (world, leaves) = manifest.restore(now)?;
        self.world = world;
        self.layout = self.world.revision();
        self.saved.clear();
        let snapshot = self.world.snapshot();
        let places: Vec<_> = snapshot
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
        let mut panes = Vec::new();
        for place in places {
            let extent =
                terminal::Extent::new(place.rect.geometry.columns(), place.rect.geometry.rows())
                    .ok_or(Failure::Payload)?;
            let mut pane = Pane::new(extent, self.history)?;
            if let Some(leaf) = leaves.get(&place.pane)
                && let Some(result) = self.attach(place.pane, leaf, &mut pane)?
            {
                panes.push(result);
            }
            self.panes.insert(place.pane, pane);
        }
        let _ = self.geometry()?;
        let sessions = manifest
            .sessions
            .iter()
            .zip(snapshot.sessions())
            .filter_map(|(saved, session)| {
                let [source, actor] = saved.prior?;
                Some(Continuity {
                    source,
                    actor,
                    target: session.id(),
                })
            })
            .collect();
        self.restoration = Some(Restoration {
            previous: manifest.instance,
            panes,
            sessions,
        });
        Ok(())
    }

    pub(crate) fn restoration(&self) -> Option<Restoration> {
        self.restoration.clone()
    }

    fn attach(
        &mut self,
        id: Id,
        leaf: &Leaf,
        pane: &mut Pane,
    ) -> Result<Option<Restored>, Failure> {
        if let Some(cwd) = &leaf.cwd {
            self.saved.insert(id, cwd.clone());
        }
        let Some(kept) = &leaf.keeper else {
            return Ok(None);
        };
        let timeout = Duration::from_secs(2);
        let mut result = Restored {
            pane: id,
            attached: false,
            receipt: false,
        };
        if let Ok(client) = Client::attach(Path::new(&kept.path), kept.instance, timeout) {
            pane.aligned = client.status().exit.is_some();
            result.attached = true;
            result.receipt = client.receipt();
            pane.process = Some(Runner::Kept(client));
            self.world.observe(id, State::Running)?;
        }
        Ok(Some(result))
    }
}
