use super::*;
#[test]
fn overlay() {
    let (mut runner, mut wire, mut world) = setup();
    let command = Command::Workspace(Operation::Decorate {
        session: runner.app.target(),
        enabled: true,
        edge: workspace::Edge::Top,
    });
    assert!(
        runner
            .submit(command.clone(), Job::Header { refused: false })
            .unwrap()
    );
    runner.channel.flush().unwrap();
    assert_eq!(wire.take().unwrap().command, command);
    let key = crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('m'),
        crossterm::event::KeyModifiers::NONE,
    );
    runner.leader = true;
    assert!(runner.key(key).unwrap().is_empty());
    assert_eq!(runner.intents.len(), 1);
    let Command::Workspace(operation) = command else {
        panic!("expected decorate")
    };
    let outcome = world.apply(Id::new(100).unwrap(), operation).unwrap();
    runner.receive(Message::Catalog(world.snapshot())).unwrap();
    runner
        .receive(Message::Reply(protocol::Reply {
            request: 1,
            result: Ok(protocol::Status::Applied(protocol::Outcome::Workspace(
                outcome,
            ))),
        }))
        .unwrap();
    runner
        .receive(Message::Finished {
            request: 1,
            result: Ok(()),
        })
        .unwrap();
    runner.release();
    runner.drain().unwrap();
    assert!(runner.intents.is_empty());
    assert!(
        runner
            .app
            .draw()
            .unwrap()
            .windows(19)
            .any(|bytes| bytes == b"No selected session")
    );
}

#[test]
fn enter() {
    let (mut runner, mut wire, mut world) = setup();
    runner.program = None;
    runner
        .stage(Gesture::Split(workspace::Axis::Columns))
        .unwrap();
    runner.drain().unwrap();
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    assert_eq!(
        wire.take().unwrap().command,
        Command::Describe(Id::new(3).unwrap())
    );
    runner
        .receive(Message::Context {
            request: 1,
            pane: Id::new(3).unwrap(),
            state: Foreground {
                pid: 20,
                session: 20,
                started: 1,
                command: "sh".into(),
                cwd: "/".into(),
            },
        })
        .unwrap();
    runner
        .receive(Message::Finished {
            request: 1,
            result: Ok(()),
        })
        .unwrap();
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    let split = wire.take().unwrap();
    let Command::Workspace(operation) = split.command else {
        panic!("expected split")
    };
    let outcome = world.apply(Id::new(100).unwrap(), operation).unwrap();
    runner.receive(Message::Catalog(world.snapshot())).unwrap();
    runner
        .receive(Message::Reply(protocol::Reply {
            request: split.id,
            result: Ok(protocol::Status::Applied(protocol::Outcome::Workspace(
                outcome,
            ))),
        }))
        .unwrap();
    runner
        .receive(Message::Finished {
            request: split.id,
            result: Ok(()),
        })
        .unwrap();
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    let start = wire.take().unwrap();
    assert_eq!(
        start.command,
        Command::Shell {
            pane: Id::new(4).unwrap(),
            cwd: Some("/".into()),
        }
    );
    let newline = crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
    );
    runner
        .stage(Gesture::Input(protocol::Input::Text("printf".into())))
        .unwrap();
    runner.event(Event::Key(newline)).unwrap();
    assert!(wire.take().is_none());
    runner
        .receive(Message::Finished {
            request: start.id,
            result: Ok(()),
        })
        .unwrap();
    runner.release();
    runner.drain().unwrap();
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    assert!(matches!(
        wire.take().unwrap().command,
        Command::Send { pane, input: protocol::Input::Text(text) }
        if pane == Id::new(4).unwrap() && text == "printf"
    ));
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    assert!(matches!(
        wire.take().unwrap().command,
        Command::Send { pane, input: protocol::Input::Key(terminal::Key::Enter) }
        if pane == Id::new(4).unwrap()
    ));
    runner.event(Event::Key(newline)).unwrap();
    runner.drain().unwrap();
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    assert!(matches!(
        wire.take().unwrap().command,
        Command::Send { pane, input: protocol::Input::Key(terminal::Key::Enter) }
        if pane == Id::new(4).unwrap()
    ));
    world
        .observe(Id::new(4).unwrap(), workspace::State::Running)
        .unwrap();
    runner.receive(Message::Catalog(world.snapshot())).unwrap();
    assert!(runner.started.is_empty());
}
