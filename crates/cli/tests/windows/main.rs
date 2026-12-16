#![cfg(all(target_os = "windows", target_arch = "x86_64"))]

mod discovery;
mod inspect;
mod job;
mod peer;
mod shell;
mod tty;
mod upgrade;

use bagua::ipc::{Connection, Service};
use protocol::{
    Command, Request,
    wire::{Message, Program},
};
use pty::Size;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    process::{Command as Exec, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use workspace::{Geometry, Id, Operation};

struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[test]
fn control() {
    let dir = peer::directory();
    let path = dir.path().join("host.sock");
    let mut service = Service::bind(&path).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let session = Id::new(1).unwrap();
    let commands = [
        Command::create(80, 24).unwrap(),
        Command::Workspace(Operation::Join {
            session,
            viewport: Geometry::new(80, 24).unwrap(),
        }),
        Command::Workspace(Operation::Acquire {
            session,
            fixed: None,
        }),
        Command::Start {
            pane: Id::new(3).unwrap(),
            program: Program {
                executable: peer::comspec(),
                arguments: vec!["/C".into(), "echo".into(), "ok".into()],
                cwd: dir.path().to_string_lossy().into_owned(),
                environment: BTreeMap::from([(
                    "SYSTEMROOT".into(),
                    peer::windows().to_string_lossy().into_owned(),
                )]),
            },
        },
    ];
    std::thread::scope(|scope| {
        let task = scope.spawn(|| service.run(&stop).unwrap());
        let guard = Stop(Arc::clone(&stop));
        let mut child = Exec::new(env!("CARGO_BIN_EXE_bagua"))
            .arg("--socket")
            .arg(&path)
            .args(["control", "--json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        for (index, command) in commands.into_iter().enumerate() {
            let request = Request::identified(index as u64 + 1, command).unwrap();
            writeln!(input, "{}", serde_json::to_string(&request).unwrap()).unwrap();
        }
        drop(input);
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let messages: Vec<serde_json::Value> = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(
            messages
                .iter()
                .any(|m| m["Finished"]["request"] == 4
                    && m["Finished"]["result"].get("Ok").is_some())
        );
        drop(guard);
        task.join().unwrap();
    });
    drop(service);
    assert!(!path.exists());
}

#[test]
fn serve() {
    use std::os::windows::{io::AsRawHandle, process::CommandExt};
    use windows_sys::Win32::System::Threading::{
        GetPriorityClass, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
    };
    let dir = peer::directory();
    let path = dir.path().join("host.sock");
    let child = Exec::new(env!("CARGO_BIN_EXE_bagua"))
        .args(["--no-config", "--socket"])
        .arg(&path)
        .arg("serve")
        .creation_flags(IDLE_PRIORITY_CLASS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut connection = loop {
        match Connection::connect(&path) {
            Ok(connection) => break connection,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => panic!("serve did not bind: {error}"),
        }
    };
    let hello = connection.receive().unwrap();
    assert!(matches!(
        hello,
        Message::Hello {
            identity: Some(_),
            ..
        }
    ));
    let priority = unsafe { GetPriorityClass(child.as_raw_handle()) };
    connection.send(&Request::new(Command::Shutdown)).unwrap();
    let _ = connection.receive();
    let output = child.wait_with_output().unwrap();
    assert_eq!(priority, NORMAL_PRIORITY_CLASS);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!path.exists());
}

#[test]
fn scheduled() {
    if !upgrade::elevated() {
        return;
    }
    let home = tempfile::Builder::new()
        .prefix("bagua & ")
        .tempdir()
        .unwrap();
    bagua::ipc::secure(home.path()).unwrap();
    let path = home.path().join("host.sock");
    let output = upgrade::scheduled(&path);
    let greetings = output
        .status
        .success()
        .then(|| (upgrade::greeting(&path), upgrade::greeting(&path)));
    peer::shutdown(&path);
    assert!(!path.exists());
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(matches!(
        greetings,
        Some((
            Message::Hello { identity: Some(_), isolated: false, instance: Some(first), .. },
            Message::Hello { identity: Some(_), isolated: false, instance: Some(second), .. },
        )) if first == second
    ));
}

#[test]
fn unknown() {
    let dir = peer::directory();
    let path = dir.path().join("host.sock");
    fs::write(&path, "keep").unwrap();
    let output = Exec::new(env!("CARGO_BIN_EXE_bagua"))
        .args(["--no-config", "--socket"])
        .arg(&path)
        .args(["catalog", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(fs::read_to_string(&path).unwrap(), "keep");
}

#[test]
fn interactive() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("bagua");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("bagua.toml"),
        "[header]\nenabled=false\ncomponents=['pane','command','cwd']\n[status]\ncomponents=['session','windows','prefix','notice','clock']\n",
    )
    .unwrap();
    let socket = home.path().join("bagua").join("runtime").join("host.sock");
    let (_login, mut first) = job::session(home.path(), Size::new(100, 30).unwrap());
    first.until("control");
    first.until("PS ");
    assert!(bagua::ipc::private(socket.parent().unwrap()).unwrap());
    first.send(b"Write-Output 'BAGUA_WIN_OK'\r");
    first.until("BAGUA_WIN_OK");
    first.send(b"\x07v");
    let deadline = Instant::now() + Duration::from_secs(45);
    while peer::catalog(&socket)
        .sessions()
        .flat_map(|session| session.windows())
        .map(|window| window.panes().count())
        .sum::<usize>()
        != 2
    {
        assert!(Instant::now() < deadline, "split did not create two panes");
        first.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    first.send(b"\x07d");
    assert_eq!(first.finish(), 0);
    let snapshot = peer::catalog(&socket);
    let session = snapshot.sessions().next().unwrap();
    assert_eq!(session.controller(), None);
    let mut second = peer::Peer::spawn(
        home.path(),
        &["enter", "work", "--existing"],
        Size::new(100, 30).unwrap(),
    );
    second.until("control");
    second.send(b"\x07!");
    assert_eq!(second.finish(), 0);
    assert_eq!(peer::catalog(&socket).sessions().count(), 0);
    peer::shutdown(&socket);
}

#[test]
fn drift() {
    let home = tempfile::tempdir().unwrap();
    let runtime = home.path().join("bagua").join("runtime");
    fs::create_dir_all(&runtime).unwrap();
    bagua::ipc::secure(&runtime).unwrap();
    let socket = runtime.join("host.sock");
    let copied = home.path().join("bagua-copy.exe");
    fs::copy(env!("CARGO_BIN_EXE_bagua"), &copied).unwrap();
    let mut host = Exec::new(&copied)
        .args(["--no-config", "--socket"])
        .arg(&socket)
        .args(["serve", "--orphan"])
        .env("LOCALAPPDATA", home.path())
        .env("USERPROFILE", home.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Connection::connect(&socket).is_err() {
        assert!(Instant::now() < deadline, "copied host did not bind");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut refused = peer::Peer::spawn(
        home.path(),
        &["--no-config", "--strict-image", "enter", "work"],
        Size::new(80, 24).unwrap(),
    );
    refused.until("different executable file");
    assert_ne!(refused.finish(), 0);
    let mut allowed = peer::Peer::spawn(
        home.path(),
        &["--no-config", "enter", "work"],
        Size::new(100, 30).unwrap(),
    );
    allowed.until("[host-drift]");
    allowed.send(b"\x07!");
    assert_eq!(allowed.finish(), 0);
    peer::shutdown(&socket);
    let _ = host.wait();
}
