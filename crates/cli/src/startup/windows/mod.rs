mod account;
mod session;
mod task;

use std::{io, os::windows::process::CommandExt, path::Path, process::Command, time::Instant};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, DETACHED_PROCESS,
};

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

pub(super) fn configure(command: &mut Command, path: &Path) {
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    command.current_dir(directory).creation_flags(
        CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB,
    );
}
