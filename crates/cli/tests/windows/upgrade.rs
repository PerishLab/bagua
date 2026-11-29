use crate::{job, peer};
use bagua::ipc::Connection;
use protocol::wire::Message;
use pty::Size;
use std::{
    process::Command as Exec,
    time::{Duration, Instant},
};

#[test]
fn upgrade() {
    let home = tempfile::tempdir().unwrap();
    let size = Size::new(120, 30).unwrap();
    let socket = home.path().join("bagua").join("runtime").join("host.sock");
    let (_login, mut first) = job::session(home.path(), size);
    first.until("PS ");
    first.send(b"$saved = 777; Write-Output ($saved + 1)\r");
    first.until("778");
    let before = instance(&socket);
    first.send(b"\x07d");
    assert_eq!(first.finish(), 0);

    let mut shell = peer::Peer::launch(home.path(), peer::comspec().into(), &["/D", "/Q"], size);
    let _permit = job::permit(shell.id());
    let exe = env!("CARGO_BIN_EXE_bagua");
    shell.send(
        format!(
            "\"{exe}\" --no-config --socket \"{}\" upgrade & exit\r",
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

    let mut next = peer::Peer::spawn(
        home.path(),
        &["--no-config", "enter", "--existing", "work"],
        size,
    );
    next.until("778");
    next.send(b"Write-Output ($saved + 2)\r");
    next.until("779");
    next.send(b"\x07d");
    assert_eq!(next.finish(), 0);
    peer::shutdown(&socket);
}

fn instance(socket: &std::path::Path) -> Option<[u8; 16]> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut conn = loop {
        match Connection::connect(socket) {
            Ok(conn) => break conn,
            Err(_) => {
                assert!(Instant::now() < deadline, "host did not bind");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    match conn.receive().unwrap() {
        Message::Hello { instance, .. } => instance,
        other => panic!("unexpected greeting: {other:?}"),
    }
}
