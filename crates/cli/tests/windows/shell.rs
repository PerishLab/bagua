use super::{job, peer};
use pty::Size;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use workspace::State;

#[test]
fn controllers() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("bagua");
    fs::create_dir_all(&config).unwrap();
    configure(&config);
    let socket = config.join("runtime/host.sock");
    let _stop = Stop(socket.clone());
    let size = Size::new(120, 35).unwrap();
    let exe = env!("CARGO_BIN_EXE_bagua");
    let mut first = console(home.path(), size);
    let _permit = job::permit(first.id());
    first.send(
        format!(
            "set \"CARGO_HOME=host-toolchain\"&set \"SSH_TTY=outer\"&\"{exe}\" enter work&exit\r"
        )
        .as_bytes(),
    );
    first.until("control");
    panes(&socket, 1);
    verify(&mut first, &socket);

    let mut next = console(home.path(), size);
    next.send(format!("set \"CARGO_HOME=client-toolchain\"&set \"SSH_CLIENT=outer\"&set \"SSH_CONNECTION=outer\"&set \"SSH_TTY=outer\"&\"{exe}\" connect 1 --take&exit\r").as_bytes());
    next.until("control");
    assert_eq!(first.finish(), 0);
    spawn(&mut next, &socket, 1);

    let mut observer = peer::Peer::spawn(home.path(), &["connect", "1", "--observe"], size);
    observer.until("Observe");
    next.send(b"\x07t");
    observer.until("control");
    spawn(&mut observer, &socket, 3);
    observer.send(b"\x07!");
    assert_eq!(observer.finish(), 0);
    assert_eq!(next.finish(), 0);
}

struct Stop(std::path::PathBuf);

impl Drop for Stop {
    fn drop(&mut self) {
        peer::shutdown(&self.0);
    }
}

fn configure(path: &Path) {
    let executable = serde_json::to_string(&peer::comspec()).unwrap();
    let arguments = [
        "/D",
        "/Q",
        "/K",
        "if not defined SSH_CLIENT if not defined SSH_CONNECTION if not defined SSH_TTY if [%CARGO_HOME%]==[host-toolchain] echo SHELL_%BAGUA_PANE%_OK",
    ];
    let arguments = serde_json::to_string(&arguments).unwrap();
    fs::write(
        path.join("bagua.toml"),
        format!("[shell]\nexecutable={executable}\nargs={arguments}\n[status]\ncomponents=['session','windows','prefix','notice']\n"),
    )
    .unwrap();
}

fn console(home: &Path, size: Size) -> peer::Peer {
    peer::Peer::launch(home, peer::comspec().into(), &["/D", "/Q"], size)
}

fn spawn(client: &mut peer::Peer, socket: &Path, previous: usize) {
    for (offset, key) in [b'=', b'-'].into_iter().enumerate() {
        client.send(&[0x07, key]);
        panes(socket, previous + offset + 1);
        verify(client, socket);
    }
}

fn verify(client: &mut peer::Peer, socket: &Path) {
    let snapshot = peer::catalog(socket);
    let session = snapshot.sessions().next().unwrap();
    let pane = session
        .windows()
        .find(|window| Some(window.id()) == session.selected())
        .unwrap()
        .focus();
    client.until(&format!("SHELL_{}_OK", pane.value()));
}

fn panes(socket: &Path, total: usize) {
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        let snapshot = peer::catalog(socket);
        let running = snapshot
            .sessions()
            .flat_map(|session| session.windows())
            .flat_map(|window| window.panes())
            .filter(|pane| pane.state() == State::Running)
            .count();
        if running == total {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "expected {total} running panes, saw {running}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}
