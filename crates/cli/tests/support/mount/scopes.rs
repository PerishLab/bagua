use super::*;

#[test]
fn isolation() {
    let lane = Lane::new();
    lane.bind("0", "A");
    let mut observer = lane.peer(false);
    observer.until("Summary A");
    assert!(!lane.command("--session", &["clear", "1"]).status.success());
    assert!(
        !lane
            .command("--control", &["bind", "0", "lab", "codex", "lab", "B"])
            .status
            .success()
    );
    assert!(
        !lane
            .command("--control", &["bind", "1", "foreign", "codex", "lab", "B"])
            .status
            .success()
    );
    let path = lane.fixture.path();
    let foreign = "[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]";
    assert!(
        !cli(
            &path,
            &[
                "--control",
                "1",
                "mount",
                "3",
                "--instance",
                foreign,
                "clear",
                "1"
            ]
        )
        .status
        .success()
    );
    std::thread::scope(|tasks| {
        let reading = tasks.spawn(|| lane.command("--session", &["read", "1", "late"]));
        let deadline = Instant::now() + Duration::from_secs(3);
        while !lane.root.path().join("started").exists() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        lane.bind("1", "B");
        observer.until("Summary B");
        assert!(!observer.text().contains("Summary A"));
        lane.bind("2", "A");
        fs::write(lane.root.path().join("release"), "").unwrap();
        let result = reading.join().unwrap();
        let fault: serde_json::Value = serde_json::from_slice(&result.stderr).unwrap();
        assert_eq!(fault["error"], "stale");
        assert!(!result.status.success());
        assert!(
            !String::from_utf8(result.stdout)
                .unwrap()
                .contains("\"Page\"")
        );
    });
    for page in ["B-one", "oversize", "many", "timeout"] {
        let result = lane.command("--session", &["read", "3", page]);
        assert!(!result.status.success());
        assert!(
            !String::from_utf8(result.stdout)
                .unwrap()
                .contains("\"Page\"")
        );
    }
    observer.until("Summary A");
    observer.send(b"\x07m");
    observer.until("Groups A");
    assert!(lane.command("--control", &["clear", "3"]).status.success());
    observer.until("Selection expired");
    assert!(!observer.text().contains("A-one"));
    observer.send(b"\x1b");
    observer.until("LIVE APP");
    observer.detach();
}

#[test]
fn panes() {
    let lane = Lane::new();
    let path = lane.fixture.path();
    assert!(
        cli(
            &path,
            &["--control", "1", "split", "3", "--axis", "columns"]
        )
        .status
        .success()
    );
    let catalog = lane.fixture.catalog();
    let second = catalog
        .sessions()
        .next()
        .unwrap()
        .windows()
        .next()
        .unwrap()
        .panes()
        .map(|p| p.id().value())
        .find(|id| *id != 3)
        .unwrap()
        .to_string();
    assert!(
        cli(
            &path,
            &[
                "--control",
                "1",
                "start",
                &second,
                "--executable",
                "/bin/sleep",
                "--cwd",
                "/",
                "--arg",
                "60"
            ]
        )
        .status
        .success()
    );
    lane.bind("0", "A");
    let mut observer = lane.peer(false);
    observer.until("Summary A");
    assert!(
        cli(
            &path,
            &[
                "--control",
                "1",
                "mount",
                &second,
                "--instance",
                &lane.instance,
                "bind",
                "0",
                "lab",
                "codex",
                "lab",
                "B"
            ]
        )
        .status
        .success()
    );
    observer.until("Summary B");
    observer.send(b"\x1b[<0;3;1M\x1b[<0;3;1m");
    observer.until("Groups A");
    observer.send(b"\r");
    observer.until("Post #7");
    assert!(!observer.text().contains("Groups B"));
    observer.send(b"\x1b");
    observer.until("LIVE APP");
    observer.detach();
    let mut owner = lane.peer(true);
    owner.until("Summary B");
    let changed = fs::read_to_string(&lane.config)
        .unwrap()
        .replace("enabled=true", "enabled=false");
    fs::write(&lane.config, changed).unwrap();
    owner.send(b"\x07r");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !owner.text().starts_with("LIVE APP") {
        assert!(
            Instant::now() < deadline,
            "header still reserved: {}",
            owner.text()
        );
        owner.pump();
    }
    owner.send(b"\x07m");
    owner.until("Groups B");
    assert!(!owner.text().contains("Groups A"));
    owner.send(b"q");
    let deadline = Instant::now() + Duration::from_secs(3);
    while owner.text().contains("Groups B") {
        assert!(Instant::now() < deadline);
        owner.pump();
    }
    owner.detach();
}

#[test]
fn restart() {
    let lane = Lane::new();
    lane.bind("0", "A");
    let mut observer = lane.peer(false);
    observer.until("Summary A");
    observer.send(b"\x07m");
    observer.until("Groups A");
    let result = Command::new(env!("CARGO_BIN_EXE_bagua"))
        .arg("--config")
        .arg(&lane.config)
        .arg("--socket")
        .arg(lane.fixture.path())
        .args(["upgrade", "--restart"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    observer.until("Reconnected as Observer");
    observer.until("LIVE APP");
    assert!(!observer.text().contains("Summary A"));
    assert!(!lane.command("--session", &["read", "1"]).status.success());
    observer.send(b"\x07m");
    observer.until("No selected session");
    observer.detach();
}

#[test]
fn timeout() {
    let lane = Lane::new();
    lane.bind("0", "offline");
    let mut owner = lane.peer(true);
    owner.until("Selected session offline");
    owner.send(b"\x07m");
    owner.until("Reading selected session");
    owner.until("Provider timeout");
    let deadline = Instant::now() + Duration::from_secs(5);
    while owner.text().matches("Provider timeout").count() < 2 {
        assert!(Instant::now() < deadline);
        owner.pump();
    }
    assert!(!owner.text().contains("Summary offline"));
    owner.send(b"q");
    owner.until("LIVE APP");
    assert!(!lane.root.path().join("input").exists());
    owner.detach();
}
