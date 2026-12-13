use super::{Error, Id, Session, Spec};
use crate::config::Loaded;
use protocol::{Failure, wire::Continuity};
use std::process::Command;

type Record = ([u8; 16], [u8; 16], Option<Continuity>);

pub(super) struct Plan(Record);

pub(super) fn claim(spec: &Spec<'_>, rpc: &Session) -> Option<Continuity> {
    let report = rpc.restoration.as_ref()?;
    let owner = spec.owner?;
    if report.previous != spec.previous? {
        return None;
    }
    report
        .sessions
        .iter()
        .copied()
        .find(|item| item.actor == owner && item.source == spec.target)
}

pub(super) fn plan(
    spec: &Spec<'_>,
    rpc: &Session,
    session: Id,
    claim: Option<Continuity>,
) -> Option<Plan> {
    let previous = spec.previous?;
    let current = rpc.instance?;
    let report = rpc.restoration.as_ref()?;
    if current == previous || report.previous != previous {
        return None;
    }
    Some(Plan((
        previous,
        current,
        claim.filter(|item| item.target == session),
    )))
}

impl Plan {
    pub(super) fn command(&self, spec: &Spec<'_>, rpc: &Session, session: Id) -> Option<Command> {
        let slot = &spec.config.slot.as_deref()?.canonicalize().ok()?;
        let image = rpc.identity?;
        if spec.image? == image || crate::startup::image(slot).ok()? != image {
            return None;
        }
        let mut command = Command::new(slot);
        command.arg("--socket").arg(spec.endpoint);
        if let Some(path) = spec.config.source() {
            command.arg("--config").arg(path);
        } else {
            command.arg("--no-config");
        }
        command
            .arg("connect")
            .arg(session.value().to_string())
            .arg("--continuation")
            .arg(serde_json::to_string(&self.0).ok()?);
        Some(command)
    }

    pub(super) fn restore(&self, rpc: &mut Session, session: Id) -> Result<(), Error> {
        let (previous, current, claim) = self.0;
        if rpc.instance != Some(current) || current == previous {
            return Err(Error::endpoint(
                "replacement host changed during client handoff",
            ));
        }
        let Some(claim) = claim else { return Ok(()) };
        let Some(report) = &rpc.restoration else {
            return Ok(());
        };
        if report.previous != previous
            || claim.target != session
            || !report.sessions.contains(&claim)
        {
            return Ok(());
        }
        match rpc.call(protocol::Command::Resume { previous, claim }, false) {
            Ok(_) => Ok(()),
            Err(error)
                if error.refused(Failure::Unavailable)
                    || error.refused(Failure::Workspace(workspace::Failure::Busy)) =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

pub(in crate::tui) fn recover(rpc: &mut Session, session: Id, origin: &str) -> Result<(), Error> {
    let record = serde_json::from_str(origin).map_err(|_| Failure::Payload)?;
    Plan(record).restore(rpc, session)
}

pub(in crate::tui) fn notice(app: &mut client::App, config: &Loaded) {
    if app.controller() {
        app.status("Reconnected; control restored");
    } else {
        app.status(config.observer());
    }
}

pub(in crate::tui) fn launch(next: Option<Command>) -> Result<(), Error> {
    let Some(mut command) = next else {
        return Ok(());
    };
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec().into())
    }
    #[cfg(target_os = "windows")]
    {
        if command.status()?.success() {
            Ok(())
        } else {
            Err(Error::endpoint(
                "replacement client exited unsuccessfully; reconnect to the retained session",
            ))
        }
    }
}
