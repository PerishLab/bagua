use super::*;
use crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
use protocol::wire::{History, Read as Slice, Scope, Screen};
use terminal::{Engine, Extent};

#[test]
fn burst() {
    let (mut runner, mut wire, _) = setup();
    let pane = Id::new(3).unwrap();
    let extent = Extent::new(80, 24).unwrap();
    let mut engine = Engine::new(extent, 500).unwrap();
    for index in 0..300 {
        engine
            .feed(format!("row-{index:03}\r\n").as_bytes())
            .unwrap();
    }
    runner
        .receive(Message::Screen {
            pane,
            state: Screen::from(&engine.snapshot()),
        })
        .unwrap();
    let wheel = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 2,
        row: 2,
        modifiers: KeyModifiers::NONE,
    });
    for _ in 0..120 {
        runner.event(wheel.clone()).unwrap();
        assert!(runner.wheel.is_none());
        assert!(runner.queue.len() <= 1);
    }
    let frame = String::from_utf8(runner.app.draw().unwrap()).unwrap();
    assert!(!frame.contains("budget full"));

    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    let first = wire.take().unwrap();
    let Command::History {
        pane: target,
        read: initial,
    } = first.command
    else {
        panic!("history command expected");
    };
    assert_eq!(target, pane);
    assert_eq!(initial.back, terminal::ROWS);
    assert!(runner.queue.is_empty());

    for _ in 0..40 {
        runner.event(wheel.clone()).unwrap();
        assert!(runner.queue.is_empty());
    }
    let range = engine.history().range();
    let scope = Scope {
        host: [9; 16],
        pane,
        epoch: engine.epoch(),
    };
    let span = u64::from(terminal::ROWS);
    runner
        .receive(Message::History {
            request: first.id,
            state: History {
                ticket: initial.ticket,
                scope,
                start: range.start,
                next: range.next,
                top: range.next - span,
                column: 0,
                bytes: range.bytes,
                evicted: range.evicted,
                screen: Screen::from(&engine.snapshot().view(usize::from(terminal::ROWS)).unwrap()),
            },
        })
        .unwrap();
    runner
        .receive(Message::Finished {
            request: first.id,
            result: Ok(()),
        })
        .unwrap();
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    let second = wire.take().unwrap();
    let Command::History { read: next, .. } = second.command else {
        panic!("follow-up history command expected");
    };
    assert_eq!(next.scope, Some(scope));
    assert_eq!(next.top, Some(range.start));
    assert!(runner.queue.is_empty());
}

#[test]
fn stale() {
    let (mut runner, mut wire, _) = setup();
    let pane = Id::new(3).unwrap();
    for ticket in 1..=5 {
        runner.queue.push_back(Queued {
            command: Command::History {
                pane,
                read: Slice {
                    ticket,
                    back: 3,
                    ..Default::default()
                },
            },
            source: None,
            cwd: None,
        });
        runner.bytes += 64;
    }
    runner.enqueue(Command::Send {
        pane,
        input: protocol::Input::Text("ok".into()),
    });
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    assert!(runner.queue.is_empty());
    assert_eq!(runner.bytes, 0);
    assert!(matches!(wire.take().unwrap().command, Command::Send { .. }));
}

#[test]
fn buffered() {
    let (mut runner, _, _) = setup();
    let now = Instant::now();
    assert!(!runner.buffered(now));
    runner
        .stage(Gesture::Input(protocol::Input::Text("x".into())))
        .unwrap();
    assert!(runner.buffered(now));
    runner.drain().unwrap();
    assert!(!runner.buffered(now));

    runner.keyboard.push(b"\x1b[<64;2;2M").unwrap();
    assert!(runner.buffered(now));
    let _ = runner.keyboard.next(now);
    assert!(!runner.buffered(now));

    runner.keyboard.push(b"\x1b[<64;2").unwrap();
    let _ = runner.keyboard.next(now);
    assert!(!runner.buffered(now));
    assert!(runner.buffered(now + Duration::from_millis(50)));
}

#[test]
fn gating() {
    let (mut runner, _, _) = setup();
    let now = Instant::now();
    let pane = Id::new(3).unwrap();
    let extent = Extent::new(80, 24).unwrap();
    let engine = Engine::new(extent, 64).unwrap();
    runner
        .receive(Message::Screen {
            pane,
            state: Screen::from(&engine.snapshot()),
        })
        .unwrap();
    for _ in 0..64 {
        runner.queue.push_back(Queued {
            command: Command::Send {
                pane,
                input: protocol::Input::Text("x".into()),
            },
            source: None,
            cwd: None,
        });
    }
    let commands = runner.app.handle(Gesture::History(-1)).unwrap();
    let [Command::History { read, .. }] = commands.as_slice() else {
        panic!("history command expected");
    };
    let snapshot = read.clone();
    assert!(runner.app.current(pane, &snapshot));
    assert!(!runner.admit(commands.into_iter().next().unwrap()));
    assert!(!runner.app.current(pane, &snapshot));

    assert!(runner.accepting());
    runner.fence = Some(intent::Fence::new(
        &Request::identified(
            1,
            Command::Workspace(Operation::Window(runner.app.target())),
        )
        .unwrap(),
    ));
    for _ in 0..64 {
        runner.stage(Gesture::History(-1)).unwrap();
    }
    assert!(!runner.accepting());
    runner.keyboard.push(b"\x1b[<64;2;2M").unwrap();
    assert!(!runner.buffered(now));
}

#[test]
fn interleaved() {
    use crossterm::event::{KeyCode, KeyEvent};
    let (mut runner, mut wire, _) = setup();
    let pane = runner.app.focus().unwrap();
    let mut engine = Engine::new(Extent::new(80, 24).unwrap(), 0).unwrap();
    engine.feed(b"\x1b[?1049h\x1b[?1000h\x1b[?1006h").unwrap();
    runner
        .receive(Message::Screen {
            pane,
            state: Screen::from(&engine.frame()),
        })
        .unwrap();
    let wheel = |column| {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column,
            row: 2,
            modifiers: KeyModifiers::NONE,
        })
    };
    runner.event(wheel(1)).unwrap();
    runner.pending().unwrap();
    runner.channel.flush().unwrap();
    assert!(
        matches!(wire.take().unwrap().command, Command::Send {input: protocol::Input::Mouse(mouse), ..} if mouse.position.x == 1)
    );
    for column in 2..20 {
        runner.event(wheel(column)).unwrap();
    }
    assert!(runner.wake().is_some());
    runner
        .event(Event::Key(KeyEvent::new(
            KeyCode::Char('a'),
            KeyModifiers::NONE,
        )))
        .unwrap();
    assert!(runner.wake().is_none());
    runner.event(wheel(20)).unwrap();
    assert_eq!(runner.queue.len(), 3);
    assert!(
        matches!(runner.queue[0].command, Command::Send { input: protocol::Input::Mouse(mouse), .. } if mouse.position.x == 19)
    );
    assert!(
        matches!(&runner.queue[1].command, Command::Send { input: protocol::Input::Text(text), .. } if text == "a")
    );
    assert!(
        matches!(runner.queue[2].command, Command::Send { input: protocol::Input::Mouse(mouse), .. } if mouse.position.x == 20)
    );
}
