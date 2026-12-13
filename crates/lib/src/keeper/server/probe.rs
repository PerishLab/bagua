use crate::{host::foreground::translate, ipc::windows::wait::wait};
use protocol::{
    Failure,
    wire::{Fault, Foreground},
};
use std::{
    io,
    os::windows::io::{AsRawHandle, RawHandle},
    thread::{Builder, JoinHandle},
    time::Duration,
};

type Reading = Result<Foreground, Fault>;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Probe {
    worker: Option<JoinHandle<Reading>>,
    detached: bool,
}

impl Probe {
    pub fn start(
        &mut self,
        read: impl FnOnce() -> Result<pty::Foreground, pty::Failure> + Send + 'static,
    ) -> Result<(), Failure> {
        if self.worker.is_some() {
            return Err(Failure::Pending);
        }
        let worker = Builder::new()
            .spawn(move || read().map_err(super::fault).and_then(translate))
            .map_err(|_| Failure::Unavailable)?;
        self.worker = Some(worker);
        self.detached = false;
        Ok(())
    }

    pub fn detach(&mut self) {
        self.detached = true;
    }

    pub fn event(&self) -> Option<RawHandle> {
        self.worker.as_ref().map(AsRawHandle::as_raw_handle)
    }

    pub fn poll(&mut self) -> io::Result<Option<Reading>> {
        let Some(handle) = self.event() else {
            return Ok(None);
        };
        if !wait(&[handle], Some(Duration::ZERO))? {
            return Ok(None);
        }
        let worker = self.worker.take().unwrap();
        let result = worker
            .join()
            .unwrap_or_else(|_| Err(Failure::Unavailable.into()));
        Ok((!self.detached).then_some(result))
    }
}
