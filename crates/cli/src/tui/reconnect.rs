mod successor;
pub(super) use successor::{launch, notice, recover};

use crate::{error::Error, session::Session};
use bagua::ipc::Connection;
use client::Terminal;
use crossterm::event::{Event, KeyCode, KeyModifiers};
use protocol::{Command, Failure, wire::Image};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use workspace::{Geometry, Id, Operation, Target};

pub(super) struct Rejoined {
    pub successor: Option<std::process::Command>,
    pub channel: bagua::ipc::Channel,
    pub actor: Id,
    pub instance: Option<[u8; 16]>,
    pub session: Id,
    pub snapshot: workspace::Snapshot,
    pub next: u64,
    pub drift: bool,
    pub isolated: bool,
    pub qualified: bool,
}

pub(super) struct Spec<'a> {
    pub endpoint: &'a Path,
    pub name: Option<&'a str>,
    pub target: Id,
    pub size: (u16, u16),
    pub reserved: u16,
    pub image: Option<Image>,
    pub config: &'a crate::config::Loaded,
    pub previous: Option<[u8; 16]>,
    pub owner: Option<Id>,
}

pub(super) fn attempt(
    spec: &Spec<'_>,
    app: &mut client::App,
    terminal: &mut Terminal,
    stop: &AtomicBool,
) -> Result<Option<Rejoined>, Error> {
    app.reconnecting(true);
    app.status("Reconnecting to host... (Esc or Ctrl-C to exit)");
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut keyboard = client::Keyboard::default();
    let mut next = Instant::now();
    let mut interval = Duration::from_millis(25);
    while !stop.load(Ordering::Relaxed) {
        if app.dirty() {
            terminal.present(app.paint()?)?;
            app.clean();
        }
        terminal.flush()?;
        if cancelled(terminal, &mut keyboard)? {
            return Ok(None);
        }
        if Instant::now() >= next {
            next = Instant::now() + interval;
            interval = (interval * 2).min(Duration::from_millis(200));
            if let Some(rejoined) = probe(spec)? {
                return Ok(Some(rejoined));
            }
        }
        if Instant::now() >= deadline {
            return Err(Error::endpoint(
                "reconnect timed out waiting for host; session state is preserved on host if running",
            ));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(None)
}

fn cancelled(terminal: &mut Terminal, keyboard: &mut client::Keyboard) -> Result<bool, Error> {
    let mut bytes = [0u8; 64];
    let count = terminal.read(&mut bytes)?;
    if count > 0 {
        let _ = keyboard.push(&bytes[..count]);
    }
    let now = Instant::now();
    while let Some(result) = keyboard.next(now) {
        if let Ok(Event::Key(key)) = result {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            if key.code == KeyCode::Esc || (ctrl && key.code == KeyCode::Char('c')) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn probe(spec: &Spec<'_>) -> Result<Option<Rejoined>, Error> {
    let Ok(connection) = Connection::connect(spec.endpoint) else {
        return Ok(None);
    };
    if connection.bounded(Duration::from_secs(2)).is_err() {
        return Ok(None);
    }
    let args = crate::options::Options {
        config: None,
        bare: true,
        json: false,
        socket: None,
        control: None,
        session: None,
        manage: None,
        lease: None,
        request: 1,
        take: false,
        observe: true,
        drift: false,
        strict: false,
        action: None,
    };
    let Ok(mut rpc) = Session::adopt(connection, &args) else {
        return Ok(None);
    };
    let mut drift = false;
    let mut qualified = false;
    if let Some(image) = spec.image
        && rpc.identity != Some(image)
    {
        let local = protocol::wire::Witness::current(env!("CARGO_PKG_VERSION"));
        if rpc
            .witness
            .as_ref()
            .is_some_and(|witness| witness.compatible(&local))
        {
            drift = true;
            qualified = true;
        } else {
            return Err(Error::endpoint(
                "replacement host compatibility witness mismatch; reconnect refused",
            ));
        }
    }
    rpc.bounded(Duration::from_secs(10))?;
    let snapshot = rpc
        .call(Command::Workspace(Operation::Read), false)?
        .ok_or(Failure::Payload)?;
    let claim = successor::claim(spec, &rpc);
    let matched = claim
        .and_then(|entry| snapshot.sessions().find(|s| s.id() == entry.target))
        .or_else(|| {
            spec.name
                .and_then(|label| snapshot.sessions().find(|s| s.name() == label))
        })
        .or_else(|| snapshot.sessions().find(|s| s.id() == spec.target))
        .or_else(|| snapshot.sessions().next());
    let Some(found) = matched else {
        return Ok(None);
    };
    let session = found.id();
    let continuation = successor::plan(spec, &rpc, session, claim);
    let successor = continuation
        .as_ref()
        .and_then(|entry| entry.command(spec, &rpc, session));
    let extent = super::extent(spec.size.0, spec.size.1, spec.reserved)
        .unwrap_or_else(|| terminal::Extent::new(80, 24).unwrap());
    let viewport = Geometry::new(
        extent.width().min(rpc.canvas.columns()),
        extent.height().min(rpc.canvas.rows()),
    )
    .unwrap();
    rpc.call(
        Command::Workspace(Operation::Join { session, viewport }),
        false,
    )?;
    if successor.is_none()
        && let Some(entry) = continuation
    {
        entry.restore(&mut rpc, session)?;
    }
    let snapshot = rpc
        .call(Command::Workspace(Operation::Read), false)?
        .ok_or(Failure::Payload)?;
    rpc.call(
        Command::Subscribe {
            target: Target::Session(session),
            after: None,
        },
        false,
    )?;
    let actor = rpc.actor;
    let next = rpc.next;
    Ok(Some(Rejoined {
        successor,
        instance: rpc.instance,
        isolated: rpc.isolated,
        channel: rpc.channel()?,
        actor,
        session,
        snapshot,
        next,
        drift,
        qualified,
    }))
}
