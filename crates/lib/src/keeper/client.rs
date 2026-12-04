use super::{
    codec::Pipe,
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

pub(crate) struct Client {
    path: PathBuf,
    instance: [u8; 16],
    pipe: Pipe,
    output: VecDeque<u8>,
    eof: bool,
    exit: Option<Exit>,
    fault: Option<Fault>,
    retiring: bool,
}

impl Client {
    pub fn spawn(
        executable: &Path,
        socket: &Path,
        pane: Id,
        launch: &keeper::Launch,
    ) -> Result<Self, Fault> {
        let (path, instance) = start(executable, socket, pane, launch)?;
        Self::attach(&path, instance, Duration::from_secs(5))
    }

    pub fn attach(path: &Path, expected: [u8; 16], limit: Duration) -> Result<Self, Fault> {
        let deadline = Instant::now() + limit;
        let conn = loop {
            match crate::ipc::Connection::connect(path) {
                Ok(conn) => break conn,
                Err(_) if Instant::now() < deadline => {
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
        let mut client = Self {
            path: path.into(),
            instance,
            pipe,
            output: VecDeque::new(),
            eof: false,
            exit: exited.map(exit),
            fault: None,
            retiring: false,
        };
        client.poll();
        Ok(client)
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
            for slot in buf.iter_mut().take(count) {
                *slot = self.output.pop_front().unwrap();
            }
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

    pub fn write(&mut self, bytes: &[u8]) -> Result<Transfer, Fault> {
        if self.pipe.closed() || self.eof {
            return Ok(Transfer::Eof);
        }
        self.pipe
            .send(&keeper::Request::Input(bytes.to_vec()))
            .map_err(native)?;
        let _ = self.pipe.flush();
        Ok(Transfer::Bytes(bytes.len()))
    }

    pub fn resize(&mut self, size: Size) -> Result<(), Fault> {
        self.pipe
            .send(&keeper::Request::Resize {
                columns: size.columns(),
                rows: size.rows(),
            })
            .map_err(native)?;
        let _ = self.pipe.flush();
        Ok(())
    }

    pub fn retire(&mut self) -> Result<(), Fault> {
        if self.retiring {
            return Ok(());
        }
        self.retiring = true;
        let _ = self.pipe.send(&keeper::Request::Terminate);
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

    pub fn context(&mut self) -> Result<Foreground, Fault> {
        self.pipe.send(&keeper::Request::Context).map_err(native)?;
        let _ = self.pipe.flush();
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            let _ = self.pipe.flush();
            while let Ok(Some(event)) = self.pipe.next::<keeper::Event>() {
                if let keeper::Event::Context(result) = event {
                    return result;
                }
                self.ingest(event);
            }
            if self.pipe.closed() {
                return Err(protocol::Failure::Unavailable.into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Err(protocol::Failure::Unavailable.into())
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn readable(&self) -> bool {
        !self.output.is_empty() || self.pipe.ready() || self.pipe.closed()
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn writable(&self) -> bool {
        !self.pipe.closed()
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn events(&self, target: &mut Vec<*mut std::ffi::c_void>) {
        self.pipe.events(target);
    }

    fn poll(&mut self) {
        let _ = self.pipe.flush();
        while let Ok(Some(event)) = self.pipe.next::<keeper::Event>() {
            self.ingest(event);
        }
        if self.pipe.closed() {
            self.eof = true;
        }
    }

    fn ingest(&mut self, event: keeper::Event) {
        match event {
            keeper::Event::Output(bytes) => self.output.extend(bytes),
            keeper::Event::Eof => self.eof = true,
            keeper::Event::Exit(value) => self.exit = Some(exit(value)),
            keeper::Event::Fault(value) => self.fault = Some(value),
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
        std::thread::sleep(Duration::from_millis(5));
    }
    Err(protocol::Failure::Unavailable.into())
}

fn exit(value: keeper::Exit) -> Exit {
    Exit {
        code: value.code,
        signal: value.signal,
    }
}
