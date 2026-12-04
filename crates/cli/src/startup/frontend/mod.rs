mod mailbox;
mod mcp;
use crate::{error::Error, options::Options, session::Session};
pub(crate) use mcp::serve;
use protocol::{
    Command, Failure,
    wire::mount::{Action, Sample, Scope},
};
use std::{
    ffi::OsString,
    io,
    os::unix::{fs::PermissionsExt, net::UnixDatagram},
    path::{Path, PathBuf},
    process::Child,
    time::Duration,
};

pub(crate) fn run(
    args: &Options,
    generation: u64,
    get: impl Fn(&str) -> Option<OsString>,
) -> Result<(), Error> {
    let number = |key| {
        get(key)
            .and_then(|value| value.to_str()?.parse().ok())
            .ok_or(Failure::Identity)
    };
    let path = get("BAGUA_SOCKET")
        .map(PathBuf::from)
        .ok_or(Failure::Target)?;
    if args.socket.as_ref().is_some_and(|socket| *socket != path)
        || args.session.is_some()
        || args.control.is_some()
    {
        return Err(Failure::Target.into());
    }
    let mut session = Session::connect(&path, args)?;
    session.bounded(Duration::from_secs(1))?;
    let scope = Scope {
        pane: Command::identity(number("BAGUA_PANE")?)?,
        instance: session.instance.ok_or(Failure::Version)?,
        generation,
    };
    session.join(number("BAGUA_SESSION")?, false)?;
    session.call(
        Command::Mount {
            scope: scope.clone(),
            action: Action::Offer,
        },
        false,
    )?;
    let directory = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let mailbox = directory.path().join("samples");
    let socket = UnixDatagram::bind(&mailbox)?;
    rustix::net::sockopt::set_socket_passcred(&socket, true).map_err(io::Error::from)?;
    let image = std::fs::metadata("/proc/self/exe")?;
    socket.set_read_timeout(Some(Duration::from_millis(200)))?;
    let mut child = launch(&mailbox, session.actor.value())?;
    let mut connection = Some(session);
    let mut buffer = [0; 1024];
    loop {
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(Error::endpoint(format!("Codex exited with {status}")))
            };
        }
        let count = match mailbox::receive(&socket, child.id(), &image, &mut buffer) {
            Ok(0) => continue,
            Ok(count) => count,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if let Some(session) = &mut connection
            && publish(session, &scope, &buffer[..count]).is_err()
        {
            connection = None;
        }
    }
}

fn launch(mailbox: &Path, actor: u64) -> Result<Child, Error> {
    let executable = std::fs::read_link("/proc/self/exe")?;
    let command = serde_json::to_string(&executable).map_err(|_| Failure::Payload)?;
    let mailbox = mailbox.to_str().ok_or(Failure::Payload)?;
    let args = serde_json::json!(["statusline", mailbox, actor.to_string()]);
    Ok(std::process::Command::new("codex")
        .args([
            "--no-daemon",
            "--enable",
            "tui_extensions_statusline",
            "-c",
            &format!("mcp_servers.bagua.command={command}"),
            "-c",
            &format!("mcp_servers.bagua.args={args}"),
            "-c",
            "tui.status_line_provider={server='bagua',tool='snapshot'}",
        ])
        .spawn()?)
}

fn publish(session: &mut Session, scope: &Scope, bytes: &[u8]) -> Result<(), Error> {
    let Ok(mut sample) = serde_json::from_slice::<Sample>(bytes) else {
        return Ok(());
    };
    if rustix::termios::tcgetpgrp(io::stdin()).ok() != Some(rustix::process::getpgrp()) {
        sample.thread = None;
    }
    let result = session.call(
        Command::Mount {
            scope: scope.clone(),
            action: Action::Sample(sample),
        },
        false,
    );
    match result {
        Err(error) if !error.refused(Failure::Stale) => Err(error),
        _ => Ok(()),
    }
}
