use super::{
    codec::{Pipe, Step},
    spawn::{native, start},
};
use protocol::wire::{Fault, Foreground, Program, keeper};
use pty::{Exit, Size, Status, Transfer};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use workspace::Id;

mod input;
#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod tests;
use input::Input;

pub(crate) struct Client {
    path: PathBuf,
    instance: [u8; 16],
    pipe: Pipe,
    binary: bool,
    input: Input,
    output: VecDeque<u8>,
    more: bool,
    eof: bool,
    exit: Option<Exit>,
    fault: Option<Fault>,
    retiring: bool,
    encoded: u64,
    describing: bool,
    context: Option<Result<Foreground, Fault>>,
}

impl Client {
    pub fn spawn(
        executable: &Path,
        socket: &Path,
        pane: Id,
        launch: &keeper::Launch,
    ) -> Result<Self, Fault> {
        let started = start(executable, socket, pane, launch)?;
        Self::connect(
            &started.path,
            started.instance,
            Duration::from_secs(5),
            Some(started.exit),
        )
    }

    pub fn attach(path: &Path, expected: [u8; 16], limit: Duration) -> Result<Self, Fault> {
        Self::connect(path, expected, limit, None)
    }

    fn connect(
        path: &Path,
        expected: [u8; 16],
        limit: Duration,
        notice: Option<std::sync::mpsc::Receiver<()>>,
    ) -> Result<Self, Fault> {
        let deadline = Instant::now() + limit;
        let conn = loop {
            match crate::ipc::Connection::connect(path) {
                Ok(conn) => break conn,
                Err(_) if Instant::now() < deadline => {
                    if notice
                        .as_ref()
                        .is_some_and(|signal| signal.try_recv().is_ok())
                    {
                        return Err(native(
                            "keeper exited before accepting the launch connection",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(native(error)),
            }
        };
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        let mut pipe = Pipe::stream(conn.stream()).map_err(native)?;
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        let mut pipe = Pipe::duplex(conn.duplex().map_err(native)?);
        let hello = wait(&mut pipe, deadline)?;
        let keeper::Event::Hello {
            version,
            capabilities,
            receipt,
            instance,
            exited,
            ..
        } = hello
        else {
            return Err(protocol::Failure::Version.into());
        };
        if version != keeper::VERSION || instance != expected {
            return Err(protocol::Failure::Version.into());
        }
        Ok(Self {
            path: path.into(),
            instance,
            pipe,
            binary: capabilities.binary,
            input: Input::new(receipt),
            output: VecDeque::new(),
            more: false,
            eof: false,
            exit: exited.map(exit),
            fault: None,
            retiring: false,
            encoded: 0,
            describing: false,
            context: None,
        })
    }

    pub fn record(&self) -> workspace::Keeper {
        workspace::Keeper {
            path: self.path.to_string_lossy().into_owned(),
            instance: self.instance,
        }
    }

    pub fn status(&self) -> Status {
        Status {
            exit: self.exit,
            io: !self.eof && !self.pipe.closed(),
            closing: self.retiring,
        }
    }

    pub fn read(&mut self, buf: &mut [u8]) -> Result<Transfer, Fault> {
        self.poll();
        if !self.output.is_empty() {
            let count = buf.len().min(self.output.len());
            let (first, second) = self.output.as_slices();
            let split = first.len().min(count);
            buf[..split].copy_from_slice(&first[..split]);
            buf[split..count].copy_from_slice(&second[..count - split]);
            self.output.drain(..count);
            return Ok(Transfer::Bytes(count));
        }
        if let Some(fault) = self.fault.take() {
            return Err(fault);
        }
        if self.eof || self.pipe.closed() {
            self.eof = true;
            return Ok(Transfer::Eof);
        }
        Ok(Transfer::Pending)
    }

    pub fn resize(&mut self, size: Size) -> Result<(), Fault> {
        self.pipe
            .request(
                &keeper::Request::Resize {
                    columns: size.columns(),
                    rows: size.rows(),
                },
                self.binary,
            )
            .map_err(native)?;
        let _ = self.pipe.flush();
        Ok(())
    }

    pub fn retire(&mut self) -> Result<(), Fault> {
        if self.retiring {
            return Ok(());
        }
        self.retiring = true;
        self.output.clear();
        let _ = self.pipe.request(&keeper::Request::Terminate, self.binary);
        let _ = self.pipe.flush();
        Ok(())
    }

    pub fn observe(&mut self) -> Result<Option<Exit>, Fault> {
        self.poll();
        if self.exit.is_none() && self.pipe.closed() {
            self.eof = true;
            self.exit = Some(Exit {
                code: None,
                signal: None,
            });
        }
        Ok(self.exit)
    }

    pub fn describe(&mut self) -> Result<(), Fault> {
        if self.describing || self.pipe.closed() || self.retiring {
            return Err(protocol::Failure::Unavailable.into());
        }
        self.pipe
            .request(&keeper::Request::Context, self.binary)
            .map_err(native)?;
        self.describing = true;
        self.context = None;
        let _ = self.pipe.flush();
        Ok(())
    }

    pub fn context(&mut self) -> Option<Result<Foreground, Fault>> {
        self.context.take().or_else(|| {
            self.pipe
                .closed()
                .then(|| Err(protocol::Failure::Unavailable.into()))
        })
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn readable(&self, output: bool) -> bool {
        let ready = !self.saturated() && self.pipe.ready();
        self.buffered(output) || ready || self.pipe.closed()
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn events(&self, target: &mut Vec<*mut std::ffi::c_void>) {
        self.pipe.events(target);
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn event(&self) -> Option<rustix::event::PollFd<'_>> {
        let read = !self.saturated();
        (read || !self.pipe.idle()).then(|| self.pipe.event(read))
    }

    pub fn encoded(&self) -> u64 {
        self.encoded
    }

    pub fn buffered(&self, output: bool) -> bool {
        let transport = !self.saturated() && (self.more || self.pipe.buffered());
        transport || (output && !self.output.is_empty())
    }

    fn saturated(&self) -> bool {
        !self.retiring && self.output.len() >= super::ring::CAPACITY
    }

    fn poll(&mut self) {
        self.more = false;
        if self.pipe.closed() {
            self.eof = true;
            return;
        }
        if let Err(error) = self.pipe.flush() {
            self.fault = Some(native(error));
        }
        let retain = !self.retiring;
        for index in 0..16 {
            if self.saturated() {
                break;
            }
            let step = match self.pipe.pull(&mut self.output, retain) {
                Ok(Some(step)) => step,
                Ok(None) => break,
                Err(error) => {
                    self.fault = Some(native(error));
                    self.pipe.close();
                    break;
                }
            };
            match step {
                Step::Output(bytes) => {
                    self.encoded = self.encoded.saturating_add(bytes as u64);
                }
                Step::Event(event) => self.ingest(event),
            }
            if self.pipe.closed() {
                break;
            }
            self.more = index == 15;
        }
        if self.pipe.closed() {
            self.eof = true;
        }
    }

    fn ingest(&mut self, event: keeper::Event) {
        match event {
            keeper::Event::Output(bytes) if !self.retiring => self.output.extend(bytes),
            keeper::Event::Output(_) => {}
            keeper::Event::Written(count) => {
                if !self.input.confirm(count as usize) {
                    self.fault = Some(protocol::Failure::Payload.into());
                    self.pipe.close();
                }
            }
            keeper::Event::Eof => self.eof = true,
            keeper::Event::Exit(value) => self.exit = Some(exit(value)),
            keeper::Event::Fault(value) => self.fault = Some(value),
            keeper::Event::Context(result) if self.describing => {
                self.describing = false;
                self.context = Some(result);
            }
            keeper::Event::Hello { .. } | keeper::Event::Context(_) => {}
        }
    }
}

pub(crate) fn launch(program: &Program, size: Size) -> keeper::Launch {
    keeper::Launch {
        program: program.clone(),
        columns: size.columns(),
        rows: size.rows(),
    }
}

fn wait(pipe: &mut Pipe, deadline: Instant) -> Result<keeper::Event, Fault> {
    while Instant::now() < deadline {
        if let Some(event) = pipe.next::<keeper::Event>().map_err(native)? {
            return Ok(event);
        }
        if pipe.closed() {
            return Err(protocol::Failure::Unavailable.into());
        }
        pipe.wait(deadline.saturating_duration_since(Instant::now()))
            .map_err(native)?;
    }
    Err(protocol::Failure::Unavailable.into())
}

fn exit(value: keeper::Exit) -> Exit {
    Exit {
        code: value.code,
        signal: value.signal,
    }
}
