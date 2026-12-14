use crate::{
    config::Loaded,
    error::Error,
    session::Session,
    startup::{self, Invocation},
};
use bagua::ipc::Connection;
use protocol::{Command, Failure, wire::Program};
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use workspace::{Operation, State};

pub(crate) struct Options {
    pub restart: bool,
    pub resume: bool,
}

pub(crate) fn run(
    path: &Path,
    args: &crate::options::Options,
    config: &Loaded,
    options: Options,
) -> Result<(), Error> {
    let invocation = config.invocation.as_ref().ok_or(Failure::Unavailable)?;
    let resolved = startup::location(path, config.runtime().is_some(), false)?;
    Upgrader {
        path: resolved,
        args,
        config,
        invocation,
    }
    .execute(options)
}

struct Upgrader<'a> {
    path: PathBuf,
    args: &'a crate::options::Options,
    config: &'a Loaded,
    invocation: &'a Invocation,
}

impl Upgrader<'_> {
    fn execute(&self, options: Options) -> Result<(), Error> {
        present(&self.invocation.executable)?;
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        super::windows::prepare()?;
        let connection = Connection::connect(&self.path)?;
        let (previous, handoff) = Session::drain(connection, self.args, options.restart)?;
        self.release(Duration::from_secs(5))?;
        let mut fresh = self.rebind(previous)?;
        let snapshot = fresh
            .call(Command::Workspace(Operation::Read), false)?
            .ok_or(Failure::Payload)?;
        let sessions = snapshot.sessions().count();
        let panes: usize = snapshot
            .sessions()
            .flat_map(|s| s.windows())
            .map(|w| w.panes().count())
            .sum();
        let resumed = if options.resume {
            self.relaunch(&mut fresh, &snapshot)?
        } else {
            0
        };
        if self.args.json {
            println!(
                "{}",
                serde_json::json!({
                    "restarted": true,
                    "handoff": handoff,
                    "sessions": sessions,
                    "panes": panes,
                    "resumed": resumed,
                    "keepers": fresh.restoration.as_ref().map(|result| &result.panes),
                })
            );
        } else {
            println!(
                "Host restarted; restored {sessions} session(s), {panes} pane(s) ({resumed} resumed)"
            );
            keepers(&fresh);
        }
        Ok(())
    }

    fn release(&self, limit: Duration) -> Result<(), Error> {
        let deadline = Instant::now() + limit;
        loop {
            match Connection::connect(&self.path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => return Ok(()),
                Ok(conn) => drop(conn),
                Err(_) => {}
            }
            if Instant::now() >= deadline {
                return Err(Error::endpoint(
                    "unknown outcome: previous host or client still holds the endpoint past drain deadline",
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn rebind(&self, previous: Option<[u8; 16]>) -> Result<Session, Error> {
        let deadline = Instant::now() + Duration::from_secs(8);
        startup::start(&self.path, self.config, self.invocation)?;
        loop {
            if let Some(session) = self.probe(previous, deadline)? {
                return Ok(session);
            }
            if Instant::now() >= deadline {
                return Err(Error::endpoint(
                    "unknown outcome: replacement host failed to bind endpoint within deadline",
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn probe(
        &self,
        previous: Option<[u8; 16]>,
        deadline: Instant,
    ) -> Result<Option<Session>, Error> {
        let conn = match Connection::connect(&self.path) {
            Ok(conn) => conn,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        conn.bounded(Duration::from_secs(2))?;
        let session = Session::adopt(conn, self.args)?;
        if previous.is_some() && session.instance == previous {
            if Instant::now() >= deadline {
                return Err(Error::endpoint(
                    "unknown outcome: endpoint still bound to previous host instance",
                ));
            }
            return Ok(None);
        }
        session.bounded(Duration::from_secs(10))?;
        Ok(Some(session))
    }

    fn relaunch(
        &self,
        session: &mut Session,
        snapshot: &workspace::Snapshot,
    ) -> Result<usize, Error> {
        let mut count = 0usize;
        for item in snapshot.sessions() {
            let pending: Vec<workspace::Id> = item
                .windows()
                .flat_map(|w| w.panes())
                .filter(|p| p.state() == State::Pending)
                .map(|p| p.id())
                .collect();
            if pending.is_empty() {
                continue;
            }
            session.join(item.id().value(), true)?;
            for pane in pending {
                let command = match self.config.program() {
                    Some(base) => Command::Start {
                        pane,
                        program: Program {
                            cwd: String::new(),
                            ..base.clone()
                        },
                    },
                    None => Command::Shell { pane, cwd: None },
                };
                session.call(command, false)?;
                count += 1;
            }
            let _ = session.call(Command::Workspace(Operation::Detach(item.id())), false);
        }
        Ok(count)
    }
}

fn present(path: &Path) -> Result<(), Error> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(Error::endpoint(
            "replacement executable is not a regular file; running host was not drained",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(Error::endpoint(
            "replacement executable is missing; running host was not drained",
        )),
        Err(error) => Err(error.into()),
    }
}

fn keepers(fresh: &Session) {
    match &fresh.restoration {
        Some(report) => {
            for entry in &report.panes {
                let state = match (entry.attached, entry.receipt) {
                    (false, _) => "keeper unavailable, original process unconfirmed",
                    (true, false) => "keeper attached, host pipe completion only",
                    (true, true) => "keeper attached, PTY write receipts",
                };
                println!("Pane {}  {state}", entry.pane.value());
            }
        }
        None => println!("Keeper restoration report unavailable"),
    }
}

#[cfg(test)]
mod checks {
    use super::*;

    #[test]
    fn missing() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("bagua.exe");
        let error = present(&path).unwrap_err();
        assert!(error.message().contains("missing"));
        assert!(error.message().contains("was not drained"));
    }

    #[test]
    fn irregular() {
        let root = tempfile::tempdir().unwrap();
        let error = present(root.path()).unwrap_err();
        assert!(error.message().contains("regular file"));
        assert!(error.message().contains("was not drained"));
    }

    #[test]
    fn regular() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("bagua.exe");
        std::fs::write(&path, []).unwrap();
        present(&path).unwrap();
    }
}
