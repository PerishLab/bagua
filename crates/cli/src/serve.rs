use crate::error::Error;
use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use signal_hook::{
    SigId,
    consts::{SIGINT, SIGTERM},
};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) struct Signals(Vec<SigId>, std::os::unix::net::UnixStream);

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
impl Signals {
    pub(crate) fn wake(&self) -> std::os::fd::BorrowedFd<'_> {
        std::os::fd::AsFd::as_fd(&self.1)
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
impl Drop for Signals {
    fn drop(&mut self) {
        for id in self.0.drain(..) {
            signal_hook::low_level::unregister(id);
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) fn listen() -> Result<(Signals, Arc<AtomicBool>), Error> {
    let stop = Arc::new(AtomicBool::new(false));
    let (wake, notify) = std::os::unix::net::UnixStream::pair()?;
    notify.set_nonblocking(true)?;
    let mut signals = Signals(Vec::new(), wake);
    for signal in [SIGINT, SIGTERM] {
        signals
            .0
            .push(signal_hook::flag::register(signal, Arc::clone(&stop))?);
        signals.0.push(signal_hook::low_level::pipe::register(
            signal,
            notify.try_clone()?,
        )?);
    }
    Ok((signals, stop))
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod ctrl {
    use std::{
        io,
        sync::{
            Arc, Mutex, OnceLock,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
    };
    use windows_sys::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, SetConsoleCtrlHandler,
    };

    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};

    type Entry = (usize, Arc<AtomicBool>, usize);

    static FLAGS: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();
    static NEXT: AtomicUsize = AtomicUsize::new(1);

    pub(crate) struct Signals(usize, OwnedHandle);

    impl Signals {
        pub(crate) fn wake(&self) -> *mut std::ffi::c_void {
            self.1.as_raw_handle()
        }
    }

    impl Drop for Signals {
        fn drop(&mut self) {
            let mut flags = table().lock().unwrap();
            flags.retain(|(id, _, _)| *id != self.0);
            if flags.is_empty() {
                unsafe {
                    SetConsoleCtrlHandler(Some(dispatch), 0);
                }
            }
        }
    }

    pub(super) fn listen() -> io::Result<(Signals, Arc<AtomicBool>)> {
        let stop = Arc::new(AtomicBool::new(false));
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let wake = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut flags = table().lock().unwrap();
        let first = flags.is_empty();
        flags.push((id, Arc::clone(&stop), raw as usize));
        if first && unsafe { SetConsoleCtrlHandler(Some(dispatch), 1) } == 0 {
            flags.pop();
            return Err(io::Error::last_os_error());
        }
        Ok((Signals(id, wake), stop))
    }

    fn table() -> &'static Mutex<Vec<Entry>> {
        FLAGS.get_or_init(|| Mutex::new(Vec::new()))
    }

    unsafe extern "system" fn dispatch(event: u32) -> i32 {
        if !matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT) {
            return 0;
        }
        if let Ok(flags) = table().lock() {
            for (_, stop, wake) in flags.iter() {
                stop.store(true, Ordering::Relaxed);
                unsafe {
                    SetEvent(*wake as _);
                }
            }
        }
        1
    }
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub(crate) use ctrl::Signals;

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub(crate) fn listen() -> Result<(Signals, Arc<AtomicBool>), Error> {
    Ok(ctrl::listen()?)
}

#[locus::trace(with = crate::observation::view(), frame = context)]
pub(crate) fn run(
    path: &Path,
    config: &crate::config::Loaded,
    invocation: &crate::startup::Invocation,
    orphan: bool,
) -> Result<(), Error> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if orphan {
        rustix::process::setsid().map_err(std::io::Error::from)?;
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        let _ = orphan;
        pty::normalize();
    }
    let (signals, stop) = listen()?;
    let mut service =
        bagua::ipc::Service::identified(path, config.history(), Some(invocation.image))?;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    service.providers(config.host());
    if let Some(shell) = &invocation.shell {
        service.shell(shell.clone(), config.workspace().cwd == "launch");
    }
    service.keeper(invocation.executable.clone());
    crate::observation::host(&mut service, context.as_ref());
    crate::observation::event::Scope(context.as_ref())
        .service(crate::observation::event::Service::Listen);
    let result = service.serve(&stop, Some(signals.wake()));
    crate::observation::event::Scope(context.as_ref())
        .service(crate::observation::event::Service::Stop(result.is_ok()));
    result?;
    Ok(())
}

pub(crate) fn keeper(socket: &Path, pane: u64, stamp: &str) -> Result<(), Error> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pty::normalize();
    let instance = bagua::keeper::parse(stamp).ok_or(protocol::Failure::Payload)?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::stdin(), &mut bytes)?;
    let spec: protocol::wire::keeper::Launch =
        serde_json::from_slice(&bytes).map_err(|_| protocol::Failure::Payload)?;
    let launch = bagua::keeper::prepare(spec).ok_or(protocol::Failure::Payload)?;
    bagua::keeper::serve(socket, pane, instance, launch)?;
    Ok(())
}
