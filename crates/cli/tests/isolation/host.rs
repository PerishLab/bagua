use super::{EXE, eof, pipe};
use bagua::ipc::Connection;
use protocol::{Command, Request, wire::Message};
use std::{
    io,
    mem::size_of_val,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    process::{Command as Exec, Stdio},
    ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{
    JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    },
    Threading::GetCurrentProcess,
};

struct Host(PathBuf);

impl Drop for Host {
    fn drop(&mut self) {
        if let Ok(mut connection) = Connection::connect(&self.0) {
            let _ = connection.bounded(Duration::from_secs(2));
            let _ = connection.receive();
            let _ = connection.send(&Request::new(Command::Shutdown));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.0.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

pub(super) fn check() {
    let _job = permit();
    let directory = tempfile::Builder::new()
        .prefix("bagua space ")
        .tempdir()
        .unwrap();
    bagua::ipc::secure(directory.path()).unwrap();
    let host = Host(directory.path().join("host.sock"));
    let mut original = command(&host.0)
        .arg("serve")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let before = instance(&host.0);

    let (reader, writer) = pipe();
    let result = command(&host.0)
        .args(["upgrade", "--restart"])
        .stdout(Stdio::from(writer))
        .status()
        .unwrap();
    assert!(result.success(), "host replacement failed: {result}");
    assert!(original.wait().unwrap().success());
    assert_ne!(instance(&host.0), before);
    eof(reader).expect("replacement host inherited the caller pipe");
}

fn permit() -> OwnedHandle {
    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    assert!(!job.is_null(), "{}", io::Error::last_os_error());
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    assert_ne!(
        unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        },
        0,
        "{}",
        io::Error::last_os_error()
    );
    assert_ne!(
        unsafe { AssignProcessToJobObject(job.as_raw_handle(), GetCurrentProcess()) },
        0,
        "{}",
        io::Error::last_os_error()
    );
    job
}

fn command(socket: &Path) -> Exec {
    let mut command = Exec::new(EXE);
    command.args(["--no-config", "--socket"]).arg(socket);
    command
}

fn instance(socket: &Path) -> [u8; 16] {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match Connection::connect(socket) {
            Ok(mut connection) => {
                connection.bounded(Duration::from_secs(2)).unwrap();
                let Message::Hello {
                    instance: Some(instance),
                    ..
                } = connection.receive().unwrap()
                else {
                    panic!("missing host instance");
                };
                return instance;
            }
            Err(error) => assert!(Instant::now() < deadline, "host did not bind: {error}"),
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
