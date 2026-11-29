use crate::{job, peer};
use bagua::ipc::Connection;
use protocol::{Command, Request, wire::Message};
use pty::Size;
use std::{
    fs,
    process::{Command as Exec, Stdio},
    time::{Duration, Instant},
};

#[test]
fn upgrade() {
    let home = tempfile::tempdir().unwrap();
    let runtime = home.path().join("bagua").join("runtime");
    fs::create_dir_all(&runtime).unwrap();
    bagua::ipc::secure(&runtime).unwrap();
    let socket = runtime.join("host.sock");
    let mut host = Exec::new(env!("CARGO_BIN_EXE_bagua"))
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
    let mut connection = loop {
        match Connection::connect(&socket) {
            Ok(connection) => break connection,
            Err(_) => {
                assert!(Instant::now() < deadline, "host did not bind");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    let before = match connection.receive().unwrap() {
        Message::Hello { instance, .. } => instance,
        other => panic!("unexpected greeting: {other:?}"),
    };
    connection
        .send(&Request::new(Command::create(80, 24).unwrap()))
        .unwrap();
    let _ = connection.receive().unwrap();
    let refused = Exec::new(env!("CARGO_BIN_EXE_bagua"))
        .args(["--no-config", "--socket"])
        .arg(&socket)
        .arg("upgrade")
        .env("LOCALAPPDATA", home.path())
        .env("USERPROFILE", home.path())
        .output()
        .unwrap();
    assert!(!refused.status.success());
    let mut shell = peer::Peer::launch(
        home.path(),
        peer::comspec().into(),
        &["/D", "/Q"],
        Size::new(120, 30).unwrap(),
    );
    let _permit = job::permit(shell.id());
    let exe = env!("CARGO_BIN_EXE_bagua");
    shell.send(
        format!(
            "\"{exe}\" --no-config --socket \"{}\" upgrade --restart & exit\r",
            socket.display()
        )
        .as_bytes(),
    );
    shell.until("Host restarted; restored 1 session(s)");
    assert_eq!(shell.finish(), 0);
    let status = Exec::new(exe)
        .args(["--no-config", "--socket"])
        .arg(&socket)
        .args(["--json", "status"])
        .env("LOCALAPPDATA", home.path())
        .env("USERPROFILE", home.path())
        .output()
        .unwrap();
    assert!(status.status.success());
    let text = String::from_utf8(status.stdout).unwrap();
    let state = text
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|item| item.get("Status")?.get("state").cloned())
        .unwrap_or_else(|| panic!("missing status payload in {text:?}"));
    assert_ne!(state["instance"], serde_json::to_value(before).unwrap());
    assert_eq!(state["sessions"], 1);
    let _ = host.wait();
    peer::shutdown(&socket);
}
