#![cfg(any(target_os = "linux", target_os = "windows"))]

#[cfg(target_os = "linux")]
#[path = "support/interactive/mod.rs"]
#[allow(dead_code)]
mod interactive;
#[cfg(target_os = "windows")]
#[path = "windows/job.rs"]
#[allow(dead_code)]
mod job;
#[cfg(target_os = "windows")]
#[path = "windows/peer.rs"]
#[allow(dead_code)]
mod peer;

use pty::Size;

fn lines() -> [String; 3] {
    [
        format!(
            "https://accounts.google.com/o/oauth2/v2/auth?client_id={}",
            "a".repeat(34)
        ),
        format!(
            "&redirect_uri=http%3A%2F%2Flocalhost%3A52145%2Foauth-callback&scope={}",
            "b".repeat(21)
        ),
        "&state=fixture".into(),
    ]
}

#[cfg(target_os = "linux")]
#[test]
fn clipboard() {
    use interactive::{Fixture, Peer, legacy};
    let lines = lines();
    assert_eq!((lines[0].len(), lines[1].len()), (89, 89));
    let expected = lines.concat();
    let script = format!(
        "stty -echo; printf '%s\\n' ' {}' ' {}' ' {}'; printf 'READY:%s\\n' \"$BAGUA_PANE\"; IFS= read -r input; if [ \"$input\" = '{expected}' ]; then printf 'MATCHED\\n'; fi; exec /bin/sleep 60",
        lines[0], lines[1], lines[2],
    );
    let fixture = Fixture::new();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("bagua.toml");
    std::fs::write(&path, legacy(&format!("[clipboard]\ntarget='osc52'\n[program]\nexecutable='/bin/sh'\nargs=['-c', '''{script}''']\ncwd='/'\nenvironment={{PATH='/usr/bin:/bin',TERM='xterm-256color'}}\n"))).unwrap();
    let mut peer = Peer::new(
        &fixture,
        &["--config", path.to_str().unwrap(), "open"],
        Size::new(185, 25).unwrap(),
    );
    peer.until("READY:3");
    peer.send(b"\x07v");
    peer.until("READY:4");
    let snapshot = fixture.catalog();
    let session = snapshot.sessions().next().unwrap();
    let window = session.windows().next().unwrap();
    assert!(
        window
            .placements(session.canvas())
            .unwrap()
            .iter()
            .any(|place| Some(place.pane) == workspace::Id::new(4)
                && place.rect.geometry.columns() == 92)
    );
    peer.send(b"\x07l");
    peer.until("Links  Enter copy");
    peer.send(b"1");
    peer.until("Copied link");
    peer.send(b"\x07p\r");
    peer.until("MATCHED");
    peer.send(b"\x07l");
    peer.until("Links  Enter copy");
    peer.send(b"o");
    peer.until("Copied link (browser unavailable)");
    peer.detach();
    let effects: Vec<_> = peer
        .output
        .split(|byte| *byte == 0x1b)
        .filter_map(|bytes| bytes.strip_prefix(b"]52;c;"))
        .collect();
    assert_eq!(effects.len(), 2);
    for effect in effects {
        assert_eq!(decode(effect), expected.as_bytes());
    }
}

#[cfg(target_os = "linux")]
fn decode(effect: &[u8]) -> Vec<u8> {
    let digits = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut decoded = Vec::new();
    let mut value = 0u32;
    let mut bits = 0;
    for byte in effect.iter().take_while(|byte| **byte != b'=') {
        value = (value << 6) | digits.iter().position(|digit| digit == byte).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            decoded.push((value >> bits) as u8);
        }
    }
    decoded
}

#[cfg(target_os = "windows")]
#[test]
fn clipboard() {
    let home = tempfile::tempdir().unwrap();
    let directory = home.path().join("bagua");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(
        directory.join("bagua.toml"),
        "[clipboard]\ntarget='local'\n",
    )
    .unwrap();
    let cleanup = Cleanup(directory.join("runtime").join("host.sock"));
    let (_login, mut peer) = job::session(home.path(), Size::new(185, 25).unwrap());
    peer.until("PS ");
    peer.send(b"\x07v");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let snapshot = peer::catalog(&cleanup.0);
        let session = snapshot.sessions().next().unwrap();
        let window = session.windows().next().unwrap();
        if window.panes().count() == 2 {
            assert!(
                window
                    .placements(session.canvas())
                    .unwrap()
                    .iter()
                    .any(|place| place.rect.geometry.columns() == 92)
            );
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        peer.pump();
    }
    let [first, second, third] = lines();
    let script = format!(
        "[Console]::Clear(); [Console]::WriteLine(' {first}'); [Console]::WriteLine(' {second}'); [Console]::WriteLine(' {third}'); [Console]::Write('READY'+'LINKS'); if ([Console]::ReadLine() -ceq '{first}{second}{third}') {{ [Console]::WriteLine('MATCH'+'ED') }}\r"
    );
    peer.send(script.as_bytes());
    peer.until("READYLINKS");
    observe(&cleanup.0, [&first, &second, &third]);
    peer.send(b"\x07l");
    peer.until("Links  Enter copy");
    peer.send(b"\r");
    peer.until("Copied link");
    peer.send(b"\x07p\r");
    peer.until("MATCHED");
    peer.send(b"\x07!");
    assert_eq!(peer.finish(), 0);
}

#[cfg(target_os = "windows")]
fn observe(path: &std::path::Path, expected: [&str; 3]) {
    use protocol::wire::Message;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_bagua"))
        .arg("--socket")
        .arg(path)
        .args(["--session", "1", "--json", "inspect", "4"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = std::str::from_utf8(&output.stdout).unwrap();
    let screen = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .find_map(|message| match message {
            Message::Screen { state, .. } => Some(state),
            _ => None,
        })
        .unwrap();
    assert_eq!(screen.extent.width(), 92);
    assert_eq!(screen.wrapped[..3], [false; 3]);
    for (cells, line) in screen.cells.chunks(92).zip(expected) {
        let text = cells
            .iter()
            .map(|cell| cell.text.as_str())
            .collect::<String>();
        assert_eq!(text.trim_end(), format!(" {line}"));
    }
}

#[cfg(target_os = "windows")]
struct Cleanup(std::path::PathBuf);

#[cfg(target_os = "windows")]
impl Drop for Cleanup {
    fn drop(&mut self) {
        peer::shutdown(&self.0);
    }
}
