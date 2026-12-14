mod inspect;
mod upgrade;

use crate::{error::Error, options::Options};
use bagua::ipc::Connection;
use protocol::{Command, Failure, Outcome, Request, Status, wire::Message};
use std::{
    io::{self, BufRead, Read},
    path::Path,
};
use workspace::{Operation, Snapshot};

enum Output {
    Silent,
    Wire,
    Text,
}

struct Greeting {
    version: u16,
    restoration: Option<protocol::wire::Restoration>,
    actor: workspace::Id,
    canvas: workspace::Geometry,
    identity: Option<protocol::wire::Image>,
    instance: Option<[u8; 16]>,
    witness: Option<protocol::wire::Witness>,
    upgrade: protocol::wire::Upgrade,
    isolated: bool,
}

pub(crate) struct Session {
    pub restoration: Option<protocol::wire::Restoration>,
    connection: Connection,
    pub actor: workspace::Id,
    pub canvas: workspace::Geometry,
    pub created: Vec<workspace::Target>,
    pub entered: Option<workspace::Id>,
    pub identity: Option<protocol::wire::Image>,
    pub instance: Option<[u8; 16]>,
    pub witness: Option<protocol::wire::Witness>,
    upgrade: protocol::wire::Upgrade,
    pub drift: bool,
    pub isolated: bool,
    pub qualified: bool,
    pub next: u64,
    json: bool,
    pub scope: Option<locus::Context>,
}

impl Session {
    pub fn channel(self) -> Result<bagua::ipc::Channel, Error> {
        Ok(self.connection.channel()?)
    }

    pub fn connect(path: &Path, args: &Options) -> Result<Self, Error> {
        if args.request == 0 {
            return Err(Failure::Identity.into());
        }
        let connection = Connection::connect(path)?;
        Self::adopt(connection, args)
    }

    pub fn adopt(connection: Connection, args: &Options) -> Result<Self, Error> {
        Self::receive(connection, args, false).map(|(session, _)| session)
    }

    #[locus::trace(with = crate::observation::view(), frame = context)]
    fn receive(
        mut connection: Connection,
        args: &Options,
        migrating: bool,
    ) -> Result<(Self, u16), Error> {
        if args.request == 0 {
            return Err(Failure::Identity.into());
        }
        let greeting = match connection.receive()? {
            Message::Hello {
                version,
                restoration,
                client,
                canvas,
                identity,
                instance,
                witness,
                upgrade,
                isolated,
            } => Greeting {
                restoration,
                version,
                actor: client,
                canvas,
                identity,
                instance,
                witness,
                upgrade,
                isolated,
            },
            _ => return Err(Failure::Version.into()),
        };
        let version = greeting.version;
        if version != protocol::VERSION && !(migrating && greeting.migratable()) {
            return Err(Failure::Version.into());
        }
        crate::observation::event::Scope(context.as_ref()).connection(greeting.actor);
        let session = Self {
            restoration: greeting.restoration,
            connection,
            scope: context,
            actor: greeting.actor,
            canvas: greeting.canvas,
            created: Vec::new(),
            entered: None,
            identity: greeting.identity,
            instance: greeting.instance,
            witness: greeting.witness,
            upgrade: greeting.upgrade,
            drift: false,
            isolated: greeting.isolated,
            qualified: false,
            next: args.request,
            json: args.json,
        };
        Ok((session, version))
    }

    pub fn bounded(&self, timeout: std::time::Duration) -> Result<(), Error> {
        Ok(self.connection.bounded(timeout)?)
    }

    pub fn join(&mut self, id: u64, acquire: bool) -> Result<(), Error> {
        let snapshot = self
            .call(Command::Workspace(Operation::Read), false)?
            .ok_or(Failure::Payload)?;
        let id = Command::identity(id)?;
        let geometry = snapshot
            .sessions()
            .find(|s| s.id() == id)
            .ok_or(Failure::Target)?
            .geometry();
        self.call(
            Command::Workspace(Operation::Join {
                session: id,
                viewport: geometry,
            }),
            false,
        )?;
        if acquire {
            self.call(
                Command::Workspace(Operation::Acquire {
                    session: id,
                    fixed: None,
                }),
                false,
            )?;
        }
        Ok(())
    }

    pub fn manage(&mut self, id: u64, lease: Option<u64>) -> Result<(), Error> {
        let snapshot = self
            .call(Command::Workspace(Operation::Read), false)?
            .ok_or(Failure::Payload)?;
        let id = Command::identity(id)?;
        let geometry = snapshot
            .sessions()
            .find(|s| s.id() == id)
            .ok_or(Failure::Target)?
            .geometry();
        self.call(
            Command::Workspace(Operation::Manage {
                session: id,
                viewport: geometry,
                lease,
            }),
            false,
        )?;
        Ok(())
    }

    pub fn call(&mut self, command: Command, visible: bool) -> Result<Option<Snapshot>, Error> {
        let request = Request::identified(self.next, command)?;
        self.next = self.next.checked_add(1).ok_or(Failure::Identity)?;
        let output = if visible {
            Output::Wire
        } else {
            Output::Silent
        };
        self.exchange(request, output)
    }

    pub fn plain(&mut self, command: Command) -> Result<(), Error> {
        let request = Request::identified(self.next, command)?;
        self.next = self.next.checked_add(1).ok_or(Failure::Identity)?;
        self.exchange(request, Output::Text)?;
        Ok(())
    }

    fn exchange(&mut self, request: Request, output: Output) -> Result<Option<Snapshot>, Error> {
        let kind = crate::observation::event::kind(&request.command);
        self.connection.send(&request).map_err(|error| {
            crate::observation::event::Scope(self.scope.as_ref()).receipt(
                kind,
                (request.id, crate::observation::event::Stage::Unknown),
            );
            Error::from(error).at(request.id)
        })?;
        crate::observation::event::Scope(self.scope.as_ref())
            .receipt(kind, (request.id, crate::observation::event::Stage::Sent));
        let mut snapshot = None;
        let mut summary = None;
        let mut screen = None;
        loop {
            let message = self.connection.receive().map_err(|error| {
                crate::observation::event::Scope(self.scope.as_ref()).receipt(
                    kind,
                    (request.id, crate::observation::event::Stage::Unknown),
                );
                Error::from(error).at(request.id)
            })?;
            match output {
                Output::Wire => self.print(&message)?,
                Output::Text => inspect::capture(&message, &mut summary, &mut screen),
                Output::Silent => {}
            }
            match message {
                Message::Reply(reply) if reply.request == request.id => {
                    crate::observation::event::Scope(self.scope.as_ref()).receipt(
                        kind,
                        (request.id, crate::observation::event::reply(&reply.result)),
                    );
                    let status = reply
                        .result
                        .map_err(|error| Error::from(error).at(request.id))?;
                    self.remember(&status);
                    snapshot = catalog(status).or(snapshot);
                }
                Message::Finished {
                    request: id,
                    result,
                } if id == request.id => {
                    crate::observation::event::Scope(self.scope.as_ref()).receipt(
                        kind,
                        (
                            request.id,
                            crate::observation::event::finish(result.is_ok()),
                        ),
                    );
                    result.map_err(|error| Error::from(error).at(request.id))?;
                    break;
                }
                _ => {}
            }
        }
        if matches!(output, Output::Text) {
            println!("{}", inspect::render(summary.as_ref(), screen.as_ref()));
        }
        Ok(snapshot)
    }

    pub fn control(&mut self) -> Result<(), Error> {
        self.json = true;
        let input = io::stdin();
        let mut reader = input.lock();
        loop {
            let mut bytes = Vec::new();
            let count = std::io::Read::take(reader.by_ref(), protocol::wire::REQUEST as u64 + 1)
                .read_until(b'\n', &mut bytes)?;
            if count == 0 {
                return Ok(());
            }
            if count > protocol::wire::REQUEST {
                return Err(Failure::Payload.into());
            }
            let request = serde_json::from_slice(&bytes).map_err(|_| Failure::Payload)?;
            self.exchange(request, Output::Wire)?;
        }
    }

    fn remember(&mut self, status: &Status) {
        if let Status::Applied(Outcome::Workspace(workspace::Outcome::Entered {
            session,
            change,
        })) = status
        {
            self.entered = Some(*session);
            self.created = change.created.clone();
        }
        if let Status::Applied(Outcome::Workspace(workspace::Outcome::Changed(change))) = status {
            self.created = change.created.clone();
        }
    }

    pub fn watch(&mut self) -> Result<(), Error> {
        self.connection.streaming()?;
        loop {
            let message = self.connection.receive()?;
            self.print(&message)?;
        }
    }

    fn print(&self, message: &Message) -> Result<(), Error> {
        if !self.json
            && let Message::Reaped { request, summary } = message
        {
            println!(
                "reaped request={request} terminated={} removed={} failed={}",
                summary.terminated, summary.removed, summary.failed
            );
            return Ok(());
        }
        let output = if self.json {
            serde_json::to_string(message)
        } else {
            serde_json::to_string_pretty(message)
        };
        println!("{}", output.map_err(|_| Failure::Payload)?);
        Ok(())
    }
}

fn catalog(status: Status) -> Option<Snapshot> {
    match status {
        Status::Applied(Outcome::Workspace(workspace::Outcome::Snapshot(value))) => Some(value),
        _ => None,
    }
}
