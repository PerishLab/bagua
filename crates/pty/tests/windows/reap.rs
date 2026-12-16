use super::script;
use pty::{Interest, Process, Transfer};
use std::{
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    System::Threading::{INFINITE, WaitForMultipleObjects},
};

#[test]
fn reap() {
    let (done, completion) = mpsc::channel();
    let worker = thread::spawn(move || {
        drain();
        done.send(()).unwrap();
    });
    assert_ne!(
        completion.recv_timeout(Duration::from_secs(10)),
        Err(RecvTimeoutError::Timeout),
        "ConPTY did not reach EOF"
    );
    worker.join().unwrap();
}

fn drain() {
    let mut process = Process::spawn(script("[Console]::Write('exit-ok'); exit 0")).unwrap();
    let mut output = Vec::new();
    let mut chunk = [0; 7];
    let mut exited = false;
    loop {
        let eof = loop {
            match process.read(&mut chunk).unwrap() {
                Transfer::Bytes(count) => output.extend_from_slice(&chunk[..count]),
                Transfer::Pending => break false,
                Transfer::Eof => break true,
            }
        };
        if let Some(exit) = process.observe().unwrap()
            && !exited
        {
            assert_eq!(exit.code, Some(0));
            assert_eq!(exit.signal, None);
            assert!(process.status().io, "console closed before the final drain");
            assert!(
                process.readable(),
                "exit must make the final drain runnable"
            );
            assert!(process.poll(Interest::Read, Duration::ZERO).unwrap().read);
            exited = true;
        }
        if eof && exited {
            break;
        }
        if !eof && process.readable() {
            continue;
        }
        let mut events = Vec::new();
        process.events(&mut events, false, !eof);
        assert!(!events.is_empty());
        let count = events.len() as u32;
        let result = unsafe { WaitForMultipleObjects(count, events.as_ptr(), 0, INFINITE) };
        assert!((WAIT_OBJECT_0..WAIT_OBJECT_0 + count).contains(&result));
    }
    assert!(!process.status().io, "console still open at EOF");
    let text = String::from_utf8_lossy(&output);
    assert!(text.contains("exit-ok"), "unexpected output: {text:?}");
}

#[test]
fn descendants() {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::WAIT_TIMEOUT,
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };

    let directory = tempfile::tempdir().unwrap();
    let mut launch = script(
        r#"
        $child = Start-Process -FilePath "$env:SystemRoot\System32\ping.exe" -ArgumentList '-n 30 127.0.0.1' -WindowStyle Hidden -PassThru
        [IO.File]::WriteAllText('pid', $child.Id.ToString())
        Start-Sleep 30
    "#,
    );
    launch.cwd = directory.path().to_owned();
    let mut process = Process::spawn(launch).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let pid = loop {
        if let Some(pid) = std::fs::read_to_string(directory.path().join("pid"))
            .ok()
            .and_then(|s| s.parse().ok())
        {
            break pid;
        }
        assert!(std::time::Instant::now() < deadline, "missing descendant");
        thread::sleep(Duration::from_millis(20));
    };
    let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    assert!(!raw.is_null());
    let child = unsafe { OwnedHandle::from_raw_handle(raw) };
    assert_eq!(
        unsafe { WaitForSingleObject(child.as_raw_handle(), 0) },
        WAIT_TIMEOUT
    );
    process.close().unwrap();
    assert_eq!(
        unsafe { WaitForSingleObject(child.as_raw_handle(), 5000) },
        WAIT_OBJECT_0
    );
}
