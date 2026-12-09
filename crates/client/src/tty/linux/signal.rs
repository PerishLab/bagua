use signal_hook::{SigId, consts::SIGWINCH, low_level};
use std::{
    io::{self, Read},
    os::{
        fd::{AsFd, BorrowedFd},
        unix::net::UnixStream,
    },
    sync::atomic::{AtomicBool, Ordering},
};

static OWNED: AtomicBool = AtomicBool::new(false);

pub(super) struct Resize {
    registration: Option<SigId>,
    wake: UnixStream,
    initial: bool,
}

impl Resize {
    pub fn install() -> io::Result<Self> {
        let (wake, notify) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        notify.set_nonblocking(true)?;
        if OWNED.swap(true, Ordering::AcqRel) {
            return Err(io::Error::other("terminal resize handler already active"));
        }
        let registration = low_level::pipe::register(SIGWINCH, notify).inspect_err(|_| {
            OWNED.store(false, Ordering::Release);
        })?;
        Ok(Self {
            registration: Some(registration),
            wake,
            initial: true,
        })
    }

    pub fn changed(&mut self) -> bool {
        if self.registration.is_none() {
            return false;
        }
        let mut changed = std::mem::take(&mut self.initial);
        let mut bytes = [0; 64];
        while let Ok(1..) = self.wake.read(&mut bytes) {
            changed = true;
        }
        changed
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.wake.as_fd()
    }

    pub fn restore(&mut self) {
        if let Some(id) = self.registration.take() {
            low_level::unregister(id);
            OWNED.store(false, Ordering::Release);
        }
    }
}

impl Drop for Resize {
    fn drop(&mut self) {
        self.restore();
    }
}
