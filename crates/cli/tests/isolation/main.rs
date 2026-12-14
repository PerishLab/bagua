#![cfg(all(target_os = "windows", target_arch = "x86_64"))]

mod host;
mod keeper;

use std::{
    fs::File,
    io::{self, Read},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_BROKEN_PIPE, HANDLE_FLAG_INHERIT, SetHandleInformation},
    System::Pipes::{CreatePipe, PeekNamedPipe},
};

const EXE: &str = env!("CARGO_BIN_EXE_bagua");

#[test]
fn isolation() {
    host::check();
    keeper::check();
}

fn pipe() -> (File, OwnedHandle) {
    let (mut reader, mut writer) = (ptr::null_mut(), ptr::null_mut());
    assert_ne!(
        unsafe {
            CreatePipe(
                &mut reader,
                &mut writer,
                &bagua::keeper::windows::security(),
                0,
            )
        },
        0,
        "{}",
        io::Error::last_os_error()
    );
    let (reader, writer) = unsafe {
        (
            File::from_raw_handle(reader),
            OwnedHandle::from_raw_handle(writer),
        )
    };
    assert_ne!(
        unsafe { SetHandleInformation(reader.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) },
        0,
        "{}",
        io::Error::last_os_error()
    );
    (reader, writer)
}

fn eof(mut reader: File) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut bytes = [0; 1024];
    loop {
        let mut available = 0;
        let ready = unsafe {
            PeekNamedPipe(
                reader.as_raw_handle(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                &mut available,
                ptr::null_mut(),
            )
        };
        if ready == 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
                Ok(())
            } else {
                Err(error)
            };
        }
        if available > 0 {
            let count = bytes.len().min(available as usize);
            reader.read_exact(&mut bytes[..count])?;
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "pipe remained open",
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
