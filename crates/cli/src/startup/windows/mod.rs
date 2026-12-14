mod account;
mod session;
mod task;

use bagua::keeper::windows::{self, Mode, Process};
use std::{io, os::windows::io::AsHandle, path::Path, process::Command, time::Instant};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, GENERIC_READ, GENERIC_WRITE};

pub(super) fn activate(command: &Command, path: &Path) -> io::Result<Option<Instant>> {
    let caller = session::current()?;
    if caller != 0 {
        return Ok(None);
    }
    let account = account::current()?;
    if !session::scheduled(caller, &account, session::list()?) {
        return Ok(None);
    }
    task::activate(command, path, &account.qualified()).map(Some)
}

pub(super) fn spawn(command: &Command, path: &Path) -> io::Result<Process> {
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let input = windows::null(GENERIC_READ)?;
    let output = windows::null(GENERIC_WRITE)?;
    windows::spawn(command, directory, [input.as_handle(), output.as_handle()], Mode::Host)
        .map_err(|error| {
            if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                return io::Error::new(error.kind(), format!(
                    "persistent host startup denied; check executable access and whether the Windows job permits breakaway: {error}"
                ));
            }
            error
        })
}
