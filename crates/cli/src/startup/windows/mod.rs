mod account;
mod session;
mod task;

use bagua::keeper::windows::{self, Mode, Process};
use std::{io, os::windows::io::AsHandle, path::Path, process::Command, time::Instant};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, GENERIC_READ, GENERIC_WRITE};

pub(super) fn activate(command: &Command, path: &Path) -> io::Result<Option<Instant>> {
    let caller = session::current()?;
    if caller != 0 && session::permits()? {
        return Ok(None);
    }
    schedule(command, path)
}

pub(super) fn schedule(command: &Command, path: &Path) -> io::Result<Option<Instant>> {
    let account = account::current()?;
    if !session::scheduled(&account, session::list()?) {
        return Ok(None);
    }
    task::activate(command, path, &account.qualified()).map(Some)
}

pub(super) fn prepare() -> io::Result<()> {
    let caller = session::current()?;
    if caller != 0 && session::permits()? {
        return Ok(());
    }
    let account = account::current()?;
    if caller == 0 || session::scheduled(&account, session::list()?) {
        return Ok(());
    }
    Err(io::Error::other(
        "replacement host cannot start: no matching interactive Windows session while the job refuses breakaway",
    ))
}

pub(super) fn denied(error: &io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)
}

pub(super) fn spawn(command: &Command, path: &Path) -> io::Result<Process> {
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let input = windows::null(GENERIC_READ)?;
    let output = windows::null(GENERIC_WRITE)?;
    windows::spawn(
        command,
        directory,
        [input.as_handle(), output.as_handle()],
        Mode::Host,
    )
}

pub(super) fn explain(error: io::Error) -> io::Error {
    if denied(&error) {
        return io::Error::new(
            error.kind(),
            format!(
                "persistent host startup denied; check executable access and whether the Windows job permits breakaway: {error}"
            ),
        );
    }
    error
}

#[cfg(test)]
mod checks {
    use super::*;

    fn caller(number: u32, permit: bool, matching: bool, denied: bool) -> bool {
        if number == 0 {
            return matching;
        }
        matching && (denied || !permit)
    }

    #[test]
    fn selection() {
        assert!(caller(0, true, true, false));
        assert!(!caller(0, true, false, false));
        assert!(!caller(1, true, true, false));
        assert!(caller(1, false, true, false));
        assert!(caller(1, true, true, true));
        assert!(!caller(1, false, false, true));
    }

    #[test]
    fn access() {
        let error = io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32);
        assert!(denied(&error));
        assert!(!denied(&io::Error::other("refused")));
        assert!(explain(error).to_string().contains("permits breakaway"));
    }
}
