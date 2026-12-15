use crate::{job, peer};
use bagua::ipc::Connection;
use protocol::wire::Message;
use pty::Size;
use std::{
    fs,
    path::Path,
    process::{Command as Exec, Output},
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

    let mut shell = peer::Peer::launch(home.path(), peer::comspec().into(), &["/D", "/Q"], size);
    let _permit = job::permit(shell.id());
    let exe = env!("CARGO_BIN_EXE_bagua");
    let replacement = home.path().join("bagua-replacement.exe");
    fs::copy(exe, &replacement).unwrap();
    shell.send(
        format!(
            "\"{}\" --no-config --socket \"{}\" upgrade & exit\r",
            replacement.display(),
            socket.display()
        )
        .as_bytes(),
    );
    shell.until("Host restarted; restored 1 session(s)");
    assert_eq!(shell.finish(), 0);
    first.until("control restored");
    first.send(b"Write-Output ($saved + 3)\r");
    first.until("780");
    first.until("[host-drift]");
    first.send(b"\x07d");
    assert_eq!(first.finish(), 0);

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

fn instance(socket: &Path) -> Option<[u8; 16]> {
    match greeting(socket) {
        Message::Hello { instance, .. } => instance,
        other => panic!("unexpected greeting: {other:?}"),
    }
}

pub(super) fn greeting(socket: &Path) -> Message {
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
    conn.bounded(Duration::from_secs(2)).unwrap();
    conn.receive().unwrap()
}

pub(super) fn elevated() -> bool {
    use std::{mem::size_of, ptr};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut token: HANDLE = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let mut info = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut size = size_of::<TOKEN_ELEVATION>() as u32;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut info).cast(),
            size,
            &mut size,
        )
    };
    unsafe {
        CloseHandle(token);
    }
    ok != 0 && info.TokenIsElevated != 0
}

pub(super) fn scheduled(socket: &Path) -> Output {
    let shell = peer::windows().join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let report = socket.with_extension("report");
    let stderr = socket.with_extension("stderr");
    let report = literal(report.to_str().unwrap());
    let stderr = literal(stderr.to_str().unwrap());
    let socket = socket.to_str().unwrap();
    let arguments = format!("--no-config --socket \"{socket}\" enter work");
    let command = format!(
        r#"
$ErrorActionPreference = 'Stop'
if ((Get-Process -Id $PID).SessionId -ne 0) {{ exit 13 }}
$child = $null
try {{
    $child = Start-Process -FilePath {} -ArgumentList {} -PassThru -WindowStyle Hidden -RedirectStandardError {stderr}
    $null = $child.Handle
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {{
        if (Test-Path -LiteralPath {}) {{ exit 0 }}
        Start-Sleep -Milliseconds 100
    }} until ($clock.Elapsed.TotalSeconds -ge 25)
    exit 15
}} catch {{
    Add-Content -LiteralPath {report} -Value $_.ToString()
    exit 16
}} finally {{
    if ($null -ne $child) {{
        if ($child.HasExited) {{
            $child.WaitForExit()
            $code = $child.ExitCode
            if ($null -eq $code) {{ $code = 'unavailable' }}
            Add-Content -LiteralPath {report} -Value "bagua enter exited with code $code"
        }} else {{
            Stop-Process -Id $child.Id -ErrorAction SilentlyContinue
        }}
    }}
}}
"#,
        literal(env!("CARGO_BIN_EXE_bagua")),
        literal(&arguments),
        literal(socket),
    );
    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$name = 'BaguaTest-' + [Guid]::NewGuid()
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes({}))
$action = New-ScheduledTaskAction -Execute {} -Argument "-NoProfile -NonInteractive -EncodedCommand $encoded"
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType S4U -RunLevel Limited
Register-ScheduledTask -TaskName $name -Action $action -Principal $principal | Out-Null
try {{
    $before = (Get-ScheduledTaskInfo -TaskName $name).LastRunTime
    Start-ScheduledTask -TaskName $name
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {{
        Start-Sleep -Milliseconds 125
        $info = Get-ScheduledTaskInfo -TaskName $name
        $state = (Get-ScheduledTask -TaskName $name).State
        if ($clock.Elapsed.TotalSeconds -ge 40) {{
            Stop-ScheduledTask -TaskName $name
            throw 'Session 0 test launcher timed out'
        }}
    }} until ($info.LastRunTime -ne $before -and $state -eq 'Ready')
    foreach ($file in @({report}, {stderr})) {{
        if (Test-Path -LiteralPath $file) {{ Get-Content -LiteralPath $file -Tail 40 }}
    }}
    Write-Output "Session 0 cold start returned $($info.LastTaskResult)"
    exit $info.LastTaskResult
}} finally {{
    Unregister-ScheduledTask -TaskName $name -Confirm:$false
}}
"#,
        literal(&command),
        literal(shell.to_str().unwrap()),
    );
    Exec::new(shell)
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(script)
        .output()
        .unwrap()
}

fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}
