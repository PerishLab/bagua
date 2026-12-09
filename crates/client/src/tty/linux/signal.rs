use rustix::process::Signal;
use std::{
    io,
    mem::{MaybeUninit, take},
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
};

#[repr(C)]
struct Action {
    address: usize,
    mask: [u64; 16],
    flags: i32,
    restorer: usize,
}

unsafe extern "C" {
    #[link_name = "sigaction"]
    fn action(signal: i32, next: *const Action, previous: *mut Action) -> i32;
}

const RESTART: i32 = 0x10000000;

static OWNED: AtomicBool = AtomicBool::new(false);
static CHANGED: AtomicBool = AtomicBool::new(false);

extern "C" fn resize(_: i32) {
    CHANGED.store(true, Ordering::Relaxed);
}

pub(super) struct Resize {
    previous: Option<Action>,
    initial: bool,
}

impl Resize {
    pub fn install() -> io::Result<Self> {
        if OWNED.swap(true, Ordering::AcqRel) {
            return Err(io::Error::other("terminal resize handler already active"));
        }
        CHANGED.store(false, Ordering::Relaxed);
        let next = Action {
            address: resize as *const () as usize,
            mask: [0; 16],
            flags: RESTART,
            restorer: 0,
        };
        let mut previous = MaybeUninit::zeroed();
        if unsafe { action(Signal::WINCH.as_raw(), &next, previous.as_mut_ptr()) } != 0 {
            OWNED.store(false, Ordering::Release);
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            previous: Some(unsafe { previous.assume_init() }),
            initial: true,
        })
    }

    pub fn changed(&mut self) -> bool {
        self.previous.is_some()
            && (take(&mut self.initial) | CHANGED.swap(false, Ordering::Relaxed))
    }

    pub fn restore(&mut self) -> io::Result<()> {
        let Some(previous) = &self.previous else {
            return Ok(());
        };
        if unsafe { action(Signal::WINCH.as_raw(), previous, null_mut()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        self.previous = None;
        OWNED.store(false, Ordering::Release);
        Ok(())
    }
}

impl Drop for Resize {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}
