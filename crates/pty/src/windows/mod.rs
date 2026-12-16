mod close;
mod env;
mod foreground;
mod handle;
mod job;
mod pipe;
mod priority;
pub use priority::normalize;
mod reader;
mod spawn;
mod writer;

use crate::{
    CHUNK, Exit, Failure, Interest, Launch, Metrics, Readiness, Size, Stage, Status, Transfer,
    metrics::Stats,
};
use handle::{Console, Handle};
use reader::Reader;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        Console::ResizePseudoConsole,
        Threading::{GetExitCodeProcess, WaitForMultipleObjects, WaitForSingleObject},
    },
};
use writer::Writer;

pub struct Process {
    console: Option<Console>,
    reader: Option<Reader>,
    writer: Option<Writer>,
    child: Option<Arc<Handle>>,
    job: Option<Handle>,
    id: u32,
    size: AtomicU32,
    exit: Option<Exit>,
    deadline: Option<Instant>,
    forced: bool,
    metrics: Stats,
}

impl Process {
    pub fn context(&self) -> Result<crate::Foreground, Failure> {
        let started = Instant::now();
        let read = self.probe();
        let result = read();
        self.metrics.probe(started.elapsed());
        result
    }

    pub fn probe(&self) -> impl FnOnce() -> Result<crate::Foreground, Failure> + use<> {
        let id = self.id;
        let child = self.child.clone().filter(|_| self.deadline.is_none());
        move || {
            foreground::read(id, child.as_deref())
                .map_err(|error| Failure::io(Stage::Inspect, error))
        }
    }

    pub fn metrics(&self) -> Metrics {
        self.metrics.snapshot()
    }

    pub fn spawn(launch: Launch) -> Result<Self, Failure> {
        spawn::start(launch)
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn readable(&self) -> bool {
        self.reader
            .as_ref()
            .is_some_and(|reader| reader.ready() || self.draining())
    }

    pub fn writable(&self) -> bool {
        self.writer.as_ref().is_some_and(Writer::ready)
    }

    pub fn events(&self, target: &mut Vec<HANDLE>, write: bool, read: bool) {
        if read && let Some(event) = self.reader.as_ref().and_then(Reader::event) {
            target.push(event);
        }
        if write && let Some(event) = self.writer.as_ref().and_then(Writer::event) {
            target.push(event);
        }
        if let Some(child) = &self.child {
            target.push(child.raw());
        }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline.filter(|_| !self.forced)
    }

    pub fn status(&self) -> Status {
        Status {
            exit: self.exit,
            io: self.console.is_some(),
            closing: self.deadline.is_some() && self.exit.is_none(),
        }
    }

    pub fn observe(&mut self) -> Result<Option<Exit>, Failure> {
        self.collect()?;
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
            && !self.forced
        {
            self.force()?;
            self.collect()?;
        }
        Ok(self.exit)
    }

    pub fn size(&self) -> Result<Size, Failure> {
        if self.console.is_none() {
            return Err(Failure::Closed);
        }
        let packed = self.size.load(Ordering::Relaxed);
        let columns = (packed >> 16) as u16;
        let rows = (packed & 0xffff) as u16;
        Size::new(columns, rows).ok_or(Failure::Input("kernel reported zero PTY size"))
    }

    pub fn resize(&self, size: Size) -> Result<(), Failure> {
        let console = self.console.as_ref().ok_or(Failure::Closed)?;
        let status = unsafe { ResizePseudoConsole(console.raw(), spawn::coord(size)) };
        if status != 0 {
            return Err(Failure::io(
                Stage::Resize,
                io::Error::from_raw_os_error(status),
            ));
        }
        self.size.store(spawn::pack(size), Ordering::Relaxed);
        Ok(())
    }

    pub fn read(&mut self, buffer: &mut [u8]) -> Result<Transfer, Failure> {
        if buffer.is_empty() {
            return Err(Failure::Input("read buffer must not be empty"));
        }
        let limit = buffer.len().min(CHUNK);
        let draining = self.draining();
        let reader = self.reader.as_mut().ok_or(Failure::Closed)?;
        let mut transfer = reader.read(buffer)?;
        if transfer == Transfer::Pending && draining {
            self.console = None;
            transfer = self.reader.as_mut().ok_or(Failure::Closed)?.read(buffer)?;
        }
        self.metrics.read(transfer, limit);
        Ok(transfer)
    }

    pub fn write(&mut self, buffer: &[u8]) -> Result<Transfer, Failure> {
        let writer = self.writer.as_mut().ok_or(Failure::Closed)?;
        let transfer = writer.write(buffer)?;
        self.metrics.write(transfer);
        Ok(transfer)
    }

    pub fn poll(&self, interest: Interest, timeout: Duration) -> Result<Readiness, Failure> {
        if timeout > Duration::from_secs(1) {
            return Err(Failure::Input("poll timeout exceeds one second"));
        }
        let reader = self.reader.as_ref().ok_or(Failure::Closed)?;
        let writer = self.writer.as_ref().ok_or(Failure::Closed)?;
        let immediate = self.state(interest);
        if immediate.read || immediate.write || immediate.closed {
            return Ok(immediate);
        }
        let mut handles: [HANDLE; 2] = [std::ptr::null_mut(); 2];
        let mut count = 0usize;
        if matches!(interest, Interest::Read | Interest::Both)
            && let Some(event) = reader.event()
        {
            handles[count] = event;
            count += 1;
        }
        if matches!(interest, Interest::Write | Interest::Both)
            && let Some(event) = writer.event()
        {
            handles[count] = event;
            count += 1;
        }
        if count == 0 {
            return Ok(self.state(interest));
        }
        let millis = timeout.as_millis().min(1000) as u32;
        let waited = unsafe { WaitForMultipleObjects(count as u32, handles.as_ptr(), 0, millis) };
        if waited == WAIT_FAILED {
            return Err(Failure::io(Stage::Poll, io::Error::last_os_error()));
        }
        if waited == WAIT_TIMEOUT {
            return Ok(Readiness::default());
        }
        Ok(self.state(interest))
    }

    fn state(&self, interest: Interest) -> Readiness {
        Readiness {
            read: matches!(interest, Interest::Read | Interest::Both) && self.readable(),
            write: matches!(interest, Interest::Write | Interest::Both) && self.writable(),
            closed: self.reader.as_ref().is_some_and(Reader::eof),
        }
    }

    fn draining(&self) -> bool {
        self.exit.is_some() && self.console.is_some()
    }

    fn collect(&mut self) -> Result<(), Failure> {
        let Some(child) = &self.child else {
            return Ok(());
        };
        match unsafe { WaitForSingleObject(child.raw(), 0) } {
            WAIT_OBJECT_0 => {
                let mut code = 0u32;
                if unsafe { GetExitCodeProcess(child.raw(), &mut code) } == 0 {
                    return Err(Failure::io(Stage::Wait, io::Error::last_os_error()));
                }
                self.exit = Some(Exit {
                    code: Some(code as i32),
                    signal: None,
                });
                self.child = None;
                self.job = None;
                self.deadline = None;
                Ok(())
            }
            WAIT_TIMEOUT => Ok(()),
            _ => Err(Failure::io(Stage::Wait, io::Error::last_os_error())),
        }
    }
}
