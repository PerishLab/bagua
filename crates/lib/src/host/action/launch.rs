use crate::{Host, keeper};
use protocol::{
    Failure,
    wire::{Fault, Program},
};
use pty::Size;
use std::thread::JoinHandle;
use workspace::Id;

pub(in crate::host) struct Launch {
    pub actor: Id,
    request: u64,
    cwd: String,
    size: Size,
    task: JoinHandle<Result<keeper::Client, Fault>>,
    wake: Wake,
}

#[cfg(target_os = "linux")]
type Wake = std::os::unix::net::UnixStream;
#[cfg(target_os = "windows")]
type Wake = crate::ipc::windows::handle::Handle;

impl Launch {
    #[cfg(target_os = "linux")]
    pub fn event(&self) -> rustix::event::PollFd<'_> {
        rustix::event::PollFd::new(&self.wake, rustix::event::PollFlags::IN)
    }

    #[cfg(target_os = "windows")]
    pub fn event(&self) -> *mut std::ffi::c_void {
        self.wake.raw()
    }
}

impl Host {
    pub(super) fn starting(
        &mut self,
        pane: Id,
        receipt: (Id, u64),
        program: Program,
        size: Size,
    ) -> Result<(), Fault> {
        let executable = self.keeper.clone().ok_or(Failure::Unavailable)?;
        let socket = self.socket.clone().ok_or(Failure::Unavailable)?;
        let spec = keeper::launch(&program, size);
        let (wake, notify) = pair().map_err(|_| Failure::Native)?;
        let task = std::thread::Builder::new()
            .name("bagua-keeper-attach".into())
            .spawn(move || {
                let _notify = Notify(notify);
                keeper::Client::spawn(&executable, &socket, pane, &spec)
            })
            .map_err(|_| Failure::Native)?;
        let (actor, request) = receipt;
        self.launches.insert(
            pane,
            Launch {
                actor,
                request,
                cwd: program.cwd,
                size,
                task,
                wake,
            },
        );
        Ok(())
    }

    pub(in crate::host) fn launches(&mut self) -> Result<(), Failure> {
        let ready: Vec<_> = self
            .launches
            .iter()
            .filter(|(_, launch)| launch.task.is_finished())
            .map(|(&id, _)| id)
            .collect();
        for id in ready {
            let Launch {
                actor,
                request,
                cwd,
                size,
                task,
                ..
            } = self.launches.remove(&id).unwrap();
            let result = task.join().unwrap_or_else(|_| Err(Failure::Native.into()));
            self.launched(id, (actor, request), (cwd, size), result)?;
        }
        Ok(())
    }

    fn launched(
        &mut self,
        id: Id,
        receipt: (Id, u64),
        launched: (String, Size),
        result: Result<keeper::Client, Fault>,
    ) -> Result<(), Failure> {
        let (actor, request) = receipt;
        let (cwd, original) = launched;
        let pane = self.panes.get_mut(&id).ok_or(Failure::Target)?;
        if pane.retiring {
            if let Ok(client) = result {
                let mut runner = keeper::Runner::Kept(client);
                if let Err(fault) = runner.retire() {
                    pane.cleanup = Some(fault);
                }
                pane.process = Some(runner);
            }
            return self.complete(actor, request, Err(Failure::Target.into()));
        }
        let result = result.map(|client| {
            let mut runner = keeper::Runner::Kept(client);
            let extent = pane.engine.extent();
            let size = Size::new(extent.width(), extent.height()).unwrap();
            if original != size
                && let Err(fault) = runner.resize(size)
            {
                pane.fault = Some(fault);
            }
            runner
        });
        self.started((actor, request), id, cwd, result)
    }
}

#[cfg(target_os = "linux")]
fn pair() -> std::io::Result<(Wake, Wake)> {
    Wake::pair()
}

#[cfg(target_os = "windows")]
fn pair() -> std::io::Result<(Wake, Wake)> {
    use windows_sys::Win32::System::Threading::CreateEventW;
    let wake = Wake::new(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) })?;
    Ok((wake.clone()?, wake))
}

struct Notify(#[cfg_attr(target_os = "linux", allow(dead_code))] Wake);

#[cfg(target_os = "windows")]
impl Drop for Notify {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Threading::SetEvent(self.0.raw());
        }
    }
}
