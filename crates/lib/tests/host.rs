#![cfg(all(target_os = "windows", target_arch = "x86_64"))]

#[path = "support/win.rs"]
mod support;

use bagua::Event;
use protocol::{Command, Failure, Input, wire::Message};
use std::sync::{Arc, Mutex};
use support::{Driver, id};
use workspace::{Operation, State, Target};

#[test]
fn lifecycle() {
    let mut driver = Driver::new();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    driver
        .host
        .events(move |event| sink.lock().unwrap().push(event));
    driver.create();
    driver.start(
        "[Console]::Write('READY'); $line = [Console]::ReadLine(); [Console]::Write('GOT:' + $line); exit 7",
    );
    driver.until(|d| d.contains("READY"));
    driver.host.disconnect(driver.actor).unwrap();
    assert_eq!(
        driver.host.world().session(id(1)).unwrap().controller(),
        None
    );
    assert_eq!(
        driver.host.world().pane(id(3)).unwrap().state(),
        State::Running
    );
    driver.actor = driver.host.connect().unwrap();
    driver.join();
    assert_eq!(
        driver.call(Command::Send {
            pane: id(3),
            input: Input::Text("hello".into())
        }),
        Err(Failure::Workspace(workspace::Failure::Observer))
    );
    driver
        .call(Command::Workspace(Operation::Acquire {
            session: id(1),
            fixed: None,
        }))
        .unwrap();
    driver
        .call(Command::Subscribe {
            target: Target::Pane(id(3)),
            after: None,
        })
        .unwrap();
    driver
        .call(Command::Send {
            pane: id(3),
            input: Input::Paste("hello\r\n".into()),
        })
        .unwrap();
    driver.until(|d| d.host.world().pane(id(3)).is_none());
    assert!(driver.host.world().session(id(1)).is_none());
    assert!(driver.messages.iter().any(|m| matches!(
        m,
        Message::Process {
            exited: true,
            code: Some(7),
            signal: None,
            ..
        }
    )));
    let recorded = events.lock().unwrap();
    assert!(recorded.contains(&Event::Start(id(3))));
    assert!(recorded.contains(&Event::Retire(id(3))));
}

#[test]
fn admission() {
    let mut driver = Driver::new();
    driver.create();
    driver.start("[Console]::Write('READY'); Start-Sleep -Seconds 30");
    driver.until(|d| d.contains("READY"));
    for _ in 1..32 {
        driver.call(Command::create(80, 24).unwrap()).unwrap();
    }
    let close = driver.submit(Command::Workspace(Operation::Close(Target::Session(id(1)))));
    assert_eq!(
        driver.call(Command::create(80, 24).unwrap()),
        Err(Failure::Capacity)
    );
    driver.until(|d| {
        d.messages.iter().any(
            |m| matches!(m, Message::Finished { request, result: Ok(()) } if *request == close),
        )
    });
    driver.call(Command::create(80, 24).unwrap()).unwrap();
    assert!(driver.host.world().session(id(97)).is_some());
}

#[test]
fn backpressure() {
    let mut driver = Driver::new();
    driver.create();
    driver.start(
        "[Console]::Write('READY'); $line = [Console]::ReadLine(); [Console]::Write('LEN:' + $line.Length); exit 0",
    );
    driver.until(|d| d.contains("READY"));
    for _ in 0..16 {
        driver.submit(Command::Send {
            pane: id(3),
            input: Input::Text("a".repeat(4096)),
        });
    }
    driver.submit(Command::Send {
        pane: id(3),
        input: Input::Text("extra".into()),
    });
    driver.until(|driver| {
        driver
            .messages
            .iter()
            .any(|m| matches!(m, Message::Reply(reply) if reply.result == Err(Failure::Capacity)))
    });
    driver.host.disconnect(driver.actor).unwrap();
    driver.actor = driver.host.connect().unwrap();
    driver.join();
    driver
        .call(Command::Workspace(Operation::Acquire {
            session: id(1),
            fixed: None,
        }))
        .unwrap();
    driver
        .call(Command::Subscribe {
            target: Target::Pane(id(3)),
            after: None,
        })
        .unwrap();
    driver.until(|d| !d.host.pending(id(1)));
    driver
        .call(Command::Send {
            pane: id(3),
            input: Input::Key(terminal::Key::Enter),
        })
        .unwrap();
    driver.until(|d| d.contains("LEN:65536"));
}

#[test]
fn burst() {
    let mut driver = Driver::new();
    driver.create();
    driver.start(
        "[Console]::Write('READY'); [void][Console]::ReadLine(); [Console]::Write(('A' * 12288) + 'BURSTEND'); Start-Sleep -Seconds 5",
    );
    driver.until(|d| d.contains("READY"));
    driver.messages.clear();
    driver
        .call(Command::Send {
            pane: id(3),
            input: Input::Key(terminal::Key::Enter),
        })
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(250));
    driver.messages.clear();
    driver.drive();
    assert!(driver.contains("BURSTEND"));
    assert!(driver.messages.iter().any(|m| match m {
        Message::Screen { state, .. } => state.bytes > 4096,
        Message::Patch { state, .. } => state.bytes > 4096,
        _ => false,
    }));
}

#[test]
fn deferred() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready");
    let gate = dir.path().join("gate");
    let held = dir.path().join("held");
    let done = dir.path().join("done");
    let script = format!(
        "[IO.File]::WriteAllText('{}', ([Console]::WindowWidth.ToString() + 'x' + [Console]::WindowHeight)); \
         while (-not (Test-Path '{}')) {{ Start-Sleep -Milliseconds 10 }}; \
         [IO.File]::WriteAllText('{}', ([Console]::WindowWidth.ToString() + 'x' + [Console]::WindowHeight)); \
         [void][Console]::ReadLine(); \
         [IO.File]::WriteAllText('{}', ([Console]::WindowWidth.ToString() + 'x' + [Console]::WindowHeight))",
        ready.display(),
        gate.display(),
        held.display(),
        done.display(),
    );
    let mut driver = Driver::new();
    driver.create();
    driver
        .call(Command::Workspace(Operation::Window(id(1))))
        .unwrap();
    let hidden = driver
        .host
        .world()
        .session(id(1))
        .unwrap()
        .windows()
        .nth(1)
        .unwrap()
        .focus();
    driver
        .call(Command::Subscribe {
            target: Target::Session(id(1)),
            after: None,
        })
        .unwrap();
    driver
        .call(Command::Start {
            pane: hidden,
            program: support::program(&script),
        })
        .unwrap();
    driver.until(|_| ready.exists());
    assert_eq!(std::fs::read_to_string(&ready).unwrap(), "80x24");

    driver
        .call(Command::Workspace(Operation::Focus(id(3))))
        .unwrap();
    driver
        .call(Command::Workspace(Operation::Resize {
            session: id(1),
            geometry: workspace::Geometry::new(80, 12).unwrap(),
        }))
        .unwrap();
    std::fs::write(&gate, b"1").unwrap();
    driver.until(|_| held.exists());
    assert_eq!(std::fs::read_to_string(&held).unwrap(), "80x24");

    driver
        .call(Command::Send {
            pane: hidden,
            input: Input::Key(terminal::Key::Enter),
        })
        .unwrap();
    driver.until(|_| done.exists());
    assert_eq!(std::fs::read_to_string(&done).unwrap(), "80x12");
}
