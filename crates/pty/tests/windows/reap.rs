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
