mod decor;
mod gating;
mod history;
mod paint;
mod recovery;
mod staging;
use super::*;
use bagua::ipc::Connection;
use protocol::wire::{Decoder, Foreground, REQUEST};
use std::{
    io::Read,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
};

struct Wire {
    stream: UnixStream,
    decoder: Decoder,
    _directory: tempfile::TempDir,
}

impl Wire {
    fn take(&mut self) -> Option<Request> {
        let mut bytes = [0; 4096];
        match self.stream.read(&mut bytes) {
            Ok(count) => self.decoder.push(&bytes[..count]).unwrap(),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => panic!("wire read failed: {error}"),
        }
        self.decoder.take().unwrap()
    }
}

fn setup() -> (Runner, Wire, workspace::World) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = directory.path().join("wire.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let local = Connection::connect(&path).unwrap();
    let (stream, _) = listener.accept().unwrap();
    stream.set_nonblocking(true).unwrap();
    let actor = Id::new(100).unwrap();
    let mut world = workspace::World::default();
    let geometry = workspace::Geometry::new(80, 24).unwrap();
    world
        .apply(
            actor,
            Operation::Enter(workspace::Entry {
                name: "workspace".into(),
                viewport: geometry,
                create: true,
                observe: false,
                fixed: false,
            }),
        )
        .unwrap();
    let mut app = App::new(
        actor,
        Id::new(1).unwrap(),
        terminal::Extent::new(80, 24).unwrap(),
    );
    app.catalog(world.snapshot()).unwrap();
    let program = Program {
        executable: "/bin/sh".into(),
        arguments: Vec::new(),
        cwd: "/".into(),
        environment: BTreeMap::new(),
    };
    (
        Runner::new(local.channel().unwrap(), app, 1, Some(program)),
        Wire {
            stream,
            decoder: Decoder::new(REQUEST),
            _directory: directory,
        },
        world,
    )
}

fn split(axis: workspace::Axis) -> Command {
    Command::Workspace(Operation::Split {
        pane: Id::new(3).unwrap(),
        split: workspace::Split {
            axis,
            ratio: workspace::Ratio::default(),
        },
    })
}

#[test]
fn resize() {
    let (mut runner, _, _) = setup();
    runner.app.clean();
    runner.event(Event::Resize(56, 17)).unwrap();
    assert!(runner.app.dirty());
    assert_eq!(runner.app.geometry().columns(), 56);
    assert!(runner.queue.is_empty());

    runner.event(Event::Resize(56, 30)).unwrap();
    let geometry = runner.app.geometry();
    assert_eq!(geometry.rows(), 30 - runner.config.decor().status.rows());
    runner.resized.as_mut().unwrap().at = Instant::now() - flow::refresh::SETTLE;
    runner.sizing().unwrap();
    assert_eq!(runner.queue.len(), 1);
    assert_eq!(
        runner.queue[0].command,
        Command::Workspace(Operation::Resize {
            session: runner.app.target(),
            geometry,
        })
    );
}

#[test]
fn ime() {
    assert_eq!(flow::refresh::VERTICAL, Duration::from_millis(55));
    let (mut runner, mut wire, mut world) = setup();
    let pane = runner.app.focus().unwrap();
    let mut engine = terminal::Engine::new(terminal::Extent::new(80, 24).unwrap(), 0).unwrap();
    engine.feed(b"\x1b[?1049h").unwrap();
    runner
        .receive(Message::Screen {
            pane,
            state: protocol::wire::Screen::from(&engine.frame()),
        })
        .unwrap();
    runner.event(Event::Resize(80, 18)).unwrap();
    runner.resized.as_mut().unwrap().at = Instant::now() - flow::refresh::SETTLE;
    runner.sizing().unwrap();
    assert!(runner.queue.is_empty());

    let decor = runner.config.decor().status.rows();
    runner.event(Event::Resize(80, 24 + decor)).unwrap();
    runner.resized.as_mut().unwrap().at = Instant::now() - flow::refresh::VERTICAL;
    runner.sizing().unwrap();
    assert!(runner.queue.is_empty());

    runner.event(Event::Resize(80, 18)).unwrap();
    runner.resized.as_mut().unwrap().at = Instant::now() - flow::refresh::VERTICAL;
    runner.sizing().unwrap();
    assert_eq!(runner.queue.len(), 1);

    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    let request = wire.take().unwrap();
    let Command::Workspace(operation @ Operation::Resize { .. }) = request.command else {
        panic!("expected resize request");
    };
    assert!(runner.queue.is_empty());

    let outcome = world.apply(runner.app.actor(), operation).unwrap();
    runner
        .receive(Message::Reply(protocol::Reply {
            request: request.id,
            result: Ok(protocol::Status::Applied(protocol::Outcome::Workspace(
                outcome,
            ))),
        }))
        .unwrap();
    runner
        .receive(Message::Finished {
            request: request.id,
            result: Ok(()),
        })
        .unwrap();
    assert!(runner.jobs.is_empty());

    runner.event(Event::Resize(80, 24 + decor)).unwrap();
    runner.resized.as_mut().unwrap().at = Instant::now() - flow::refresh::VERTICAL;
    runner.sizing().unwrap();
    assert_eq!(runner.queue.len(), 1);
}

#[test]
fn projected() {
    let (mut runner, _, _) = setup();
    let pane = runner.app.focus().unwrap();
    let decor = runner.config.decor().status.rows();
    let mut engine = terminal::Engine::new(terminal::Extent::new(80, 24).unwrap(), 0).unwrap();
    engine.feed(b"prompt> ").unwrap();
    runner
        .receive(Message::Screen {
            pane,
            state: protocol::wire::Screen::from(&engine.frame()),
        })
        .unwrap();

    runner.event(Event::Resize(80, 18)).unwrap();
    assert!(runner.app.deferring());
    runner.resized.as_mut().unwrap().at = Instant::now() - flow::refresh::VERTICAL;
    runner.sizing().unwrap();
    assert!(runner.queue.is_empty());

    runner.event(Event::Resize(80, 24 + decor)).unwrap();
    assert!(!runner.app.deferring());
    runner.resized.as_mut().unwrap().at = Instant::now() - flow::refresh::VERTICAL;
    runner.sizing().unwrap();
    assert!(runner.queue.is_empty());

    runner.event(Event::Resize(80, 18)).unwrap();
    assert!(runner.app.deferring());
    runner.resized.as_mut().unwrap().at = Instant::now() - flow::refresh::VERTICAL;
    runner.sizing().unwrap();
    assert!(runner.queue.is_empty());

    engine.feed(b"\x1b[?1049h").unwrap();
    runner
        .receive(Message::Screen {
            pane,
            state: protocol::wire::Screen::from(&engine.frame()),
        })
        .unwrap();
    assert!(!runner.app.deferring());
    runner.sizing().unwrap();
    assert_eq!(runner.queue.len(), 1);
    assert_eq!(
        runner.queue[0].command,
        Command::Workspace(Operation::Resize {
            session: runner.app.target(),
            geometry: runner.app.geometry(),
        })
    );
}

#[test]
fn order() {
    let (mut runner, mut wire, _) = setup();
    let first = split(workspace::Axis::Columns);
    let second = split(workspace::Axis::Rows);
    runner.enqueue(first.clone());
    runner.enqueue(second);
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    assert_eq!(
        wire.take().unwrap().command,
        Command::Describe(Id::new(3).unwrap())
    );
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    assert!(wire.take().is_none());
    runner
        .receive(Message::Context {
            request: 1,
            pane: Id::new(3).unwrap(),
            state: Foreground {
                pid: 20,
                session: 20,
                started: 1,
                command: "sh".into(),
                cwd: "/tmp".into(),
            },
        })
        .unwrap();
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    let request = wire.take().unwrap();
    assert_eq!(request.id, 2);
    assert_eq!(request.command, first);
    assert!(matches!(runner.jobs.get(&2), Some(Job::Spawn(Some(cwd))) if cwd == "/tmp"));
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    assert_eq!(
        wire.take().unwrap().command,
        Command::Describe(Id::new(3).unwrap())
    );
}

#[test]
fn refusal() {
    let (mut runner, mut wire, _) = setup();
    runner.enqueue(split(workspace::Axis::Columns));
    runner.enqueue(split(workspace::Axis::Rows));
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    wire.take().unwrap();
    runner
        .receive(Message::Finished {
            request: 1,
            result: Err(Failure::Native.into()),
        })
        .unwrap();
    assert_eq!(runner.queue.len(), 1);
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    assert_eq!(
        wire.take().unwrap().command,
        Command::Describe(Id::new(3).unwrap())
    );
    assert!(wire.take().is_none());
}

#[test]
fn prefix() {
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    let (mut runner, _, _) = setup();
    let control = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL);
    runner.key(control).unwrap();
    assert!(runner.leader);
    let release = KeyEvent::new_with_kind(
        KeyCode::Char('g'),
        KeyModifiers::CONTROL,
        KeyEventKind::Release,
    );
    runner.key(release).unwrap();
    assert!(runner.leader);
    runner.event(Event::Paste("=\\".into())).unwrap();
    assert!(!runner.leader);
    runner.drain().unwrap();
    assert_eq!(runner.queue.len(), 1);
    assert!(
        runner
            .queue
            .iter()
            .all(|item| matches!(item.command, Command::Send { .. }))
    );
}
