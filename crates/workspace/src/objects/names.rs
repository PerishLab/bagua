use crate::{Failure, Id, Target, World};

impl World {
    pub(crate) fn rename(
        &mut self,
        actor: Id,
        target: Target,
        name: String,
    ) -> Result<(), Failure> {
        if !crate::valid(&name) {
            return Err(Failure::Name);
        }
        let (session, window) = self.location(target)?;
        match target {
            Target::Session(_) => {
                self.sessions[&session].require(actor)?;
                if self.find(&name).is_some_and(|found| found.id() != session) {
                    return Err(Failure::Conflict);
                }
                self.sessions.get_mut(&session).unwrap().name = name;
            }
            Target::Window(_) => {
                let (controller, _) = self.sessions[&session].acting(actor)?;
                if !controller && self.sessions[&session].selected() == Some(window.unwrap()) {
                    return Err(Failure::Busy);
                }
                let session = self.sessions.get_mut(&session).unwrap();
                if session
                    .windows
                    .values()
                    .any(|found| found.name() == name && Some(found.id()) != window)
                {
                    return Err(Failure::Conflict);
                }
                let window = session.windows.get_mut(&window.unwrap()).unwrap();
                window.name = name;
                window.automatic = false;
            }
            Target::Pane(pane) => {
                self.permit(actor, pane)?;
                return Err(Failure::State);
            }
        }
        Ok(())
    }
}
