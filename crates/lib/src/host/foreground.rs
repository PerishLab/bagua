use super::Host;
use protocol::{
    Failure, Status,
    wire::{Fault, Foreground, Message},
};
use workspace::{Id, Target};

impl Host {
    pub(super) fn describe(&mut self, actor: Id, request: u64, pane: Id) -> Result<(), Failure> {
        self.world.watch(actor, Target::Pane(pane))?;
        match self.context(pane) {
            Ok(state) => {
                let message = Message::Context {
                    request,
                    pane,
                    state,
                };
                self.clients[&actor].reserve(&message)?;
                self.reply(actor, request, Ok(Status::Admitted))?;
                self.deliver(actor, message)?;
                self.complete(actor, request, Ok(()))
            }
            Err(fault) => {
                self.reply(actor, request, Ok(Status::Admitted))?;
                self.complete(actor, request, Err(fault))
            }
        }
    }

    pub(super) fn context(&mut self, pane: Id) -> Result<Foreground, Fault> {
        let process = self
            .panes
            .get_mut(&pane)
            .and_then(|pane| pane.process.as_mut())
            .ok_or_else(|| Fault::from(Failure::Unavailable))?;
        process.context()
    }
}

pub(crate) fn translate(state: pty::Foreground) -> Result<Foreground, Fault> {
    let pty::Foreground {
        pid,
        session,
        started,
        command,
        cwd,
    } = state;
    let cwd = cwd
        .into_os_string()
        .into_string()
        .map_err(|_| Fault::from(Failure::Payload))?;
    Ok(Foreground {
        pid,
        session,
        started,
        command,
        cwd,
    })
}
