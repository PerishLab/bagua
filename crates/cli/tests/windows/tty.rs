use super::{job, peer};
use pty::Size;

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }
    haystack
        .windows(needle.len())
        .filter(|window| *window == needle)
        .count()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    count(haystack, needle) > 0
}

#[test]
fn title() {
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("bagua").join("runtime").join("host.sock");
    let powershell = peer::windows().join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut shell = peer::Peer::launch(
        home.path(),
        powershell,
        &["-NoLogo", "-NoProfile"],
        Size::new(100, 30).unwrap(),
    );
    let _job = job::permit(shell.id());
    shell.until("PS ");
    shell.send(
        b"$Host.UI.RawUI.WindowTitle = 'BAGUA_PRIOR_TITLE'; Write-Output ('READY_' + 'PRIOR')\r",
    );
    shell.until("READY_PRIOR");
    let entered = shell.raw().len();
    let exe = env!("CARGO_BIN_EXE_bagua");
    let command = format!(
        "& '{exe}' --no-config enter work; Write-Output ('AFTER' + ':' + $Host.UI.RawUI.WindowTitle)\r"
    );
    shell.send(command.as_bytes());
    shell.until(" work  1:");
    shell.until("PS ");
    let active = shell.raw().len();
    assert_eq!(count(&shell.raw()[entered..active], b"\x1b]0;bagua\x07"), 1);
    shell.send(b"\x1b[I\x1b[O\x1b[IWrite-Output ('BAGUA_FOCUS_' + 'OK')\r");
    shell.until("BAGUA_FOCUS_OK");
    shell.send(b"\x1b[O\x1b[IWrite-Output ('BAGUA_FOCUS_' + 'DONE')\r");
    shell.until("BAGUA_FOCUS_DONE");
    let during = &shell.raw()[active..];
    assert_eq!(count(during, b"\x1b]0;"), 0);
    assert!(!contains(
        &shell.raw()[entered..],
        b"Unsupported key sequence"
    ));
    assert!(!shell.text().contains("Unsupported key sequence"));
    let detaching = shell.raw().len();
    shell.send(b"\x07d");
    shell.until("AFTER:BAGUA_PRIOR_TITLE");
    let restored = &shell.raw()[detaching..];
    assert_eq!(count(restored, b"\x1b]0;BAGUA_PRIOR_TITLE\x07"), 1);
    assert_eq!(count(restored, b"\x1b]0;"), 1);
    assert!(!contains(
        &shell.raw()[entered..],
        b"Unsupported key sequence"
    ));
    shell.send(b"exit\r");
    assert_eq!(shell.finish(), 0);
    peer::shutdown(&socket);
}
