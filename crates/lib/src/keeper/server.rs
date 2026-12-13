mod input;
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod probe;
mod wait;

use super::{codec::Pipe, ring::Ring};
use input::Input;
use protocol::wire::{Fault, keeper};
use pty::{CHUNK, Process, Size, Transfer};
use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use crate::ipc::socket::{Socket, peer};

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
use crate::ipc::windows::{duplex::Duplex, socket::Socket};

pub fn serve(path: &Path, pane: u64, instance: [u8; 16], launch: pty::Launch) -> io::Result<()> {
    let socket = Socket::bind(path)?;
    let process = Process::spawn(launch).map_err(|error| io::Error::other(fault(error).message))?;
    let mut server = Server {
        socket,
        process,
        pane,
        instance,
        ring: Ring::default(),
        link: None,
        input: Input::default(),
        eof: false,
        exit: None,
        terminating: false,
        drain: None,
        joining: Some(Instant::now() + Duration::from_secs(5)),
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        probe: probe::Probe::default(),
    };
    while server.step()? {}
    Ok(())
}

struct Server {
    socket: Socket,
    process: Process,
    pane: u64,
    instance: [u8; 16],
    ring: Ring,
    link: Option<Pipe>,
    input: Input,
    eof: bool,
    exit: Option<pty::Exit>,
    terminating: bool,
    drain: Option<Instant>,
    joining: Option<Instant>,
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    probe: probe::Probe,
}

impl Server {
    fn step(&mut self) -> io::Result<bool> {
        self.accept()?;
        let requests = self.requests();
        self.write();
        let pumping = self.pump();
        self.observe();
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        if let Some(result) = self.probe.poll()? {
            let result = if self.terminating || self.exit.is_some() {
                Err(protocol::Failure::Unavailable.into())
            } else {
                result
            };
            self.emit(keeper::Event::Context(result));
        }
        self.flush();
        if !self.active() {
            return Ok(false);
        }
        if requests && self.link.is_some() && !self.input.full() {
            return Ok(true);
        }
        if pumping && self.readable() {
            return Ok(true);
        }
        self.wait()?;
        Ok(true)
    }

    fn active(&mut self) -> bool {
        if self.exit.is_none() || (!self.eof && !self.terminating) {
            return true;
        }
        if let Some(joining) = self.joining {
            self.drain = Some(joining);
            return Instant::now() < joining;
        }
        let deadline = self
            .drain
            .get_or_insert_with(|| Instant::now() + Duration::from_secs(2));
        let pending = self.link.as_ref().is_some_and(|link| !link.idle());
        Instant::now() < *deadline && pending
    }

    fn emit(&mut self, event: keeper::Event) {
        if let Some(link) = &mut self.link {
            let _ = link.send(&event);
        }
    }

    fn accept(&mut self) -> io::Result<()> {
        let Some(mut link) = accept(&mut self.socket)? else {
            return Ok(());
        };
        let hello = keeper::Event::Hello {
            version: keeper::VERSION,
            capabilities: keeper::Capability::current(),
            pane: self.pane,
            instance: self.instance,
            pid: self.process.id(),
            exited: self.exit.map(convert),
            receipt: true,
        };
        link.send(&hello)?;
        for bytes in self.ring.chunks() {
            link.output(bytes)?;
        }
        if self.eof {
            link.send(&keeper::Event::Eof)?;
        }
        if let Some(exit) = self.exit {
            link.send(&keeper::Event::Exit(convert(exit)))?;
        }
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        self.probe.detach();
        self.input.detach();
        self.link = Some(link);
        self.joining = None;
        self.drain = None;
        Ok(())
    }

    fn pump(&mut self) -> bool {
        let mut buf = [0u8; CHUNK];
        for _ in 0..16 {
            if !self.readable() {
                return true;
            }
            match self.process.read(&mut buf) {
                Ok(Transfer::Bytes(count)) => {
                    let chunk = &buf[..count];
                    self.ring.push(chunk);
                    if let Some(link) = &mut self.link {
                        let _ = link.output(chunk);
                    }
                }
                Ok(Transfer::Pending) => return false,
                Ok(Transfer::Eof) => {
                    self.eof = true;
                    self.emit(keeper::Event::Eof);
                    return false;
                }
                Err(error) => {
                    self.emit(keeper::Event::Fault(fault(error)));
                    return false;
                }
            }
        }
        true
    }

    fn readable(&self) -> bool {
        !self.eof && !self.terminating && !self.congested()
    }

    fn congested(&self) -> bool {
        self.link.as_ref().is_some_and(Pipe::congested)
    }

    fn detach(&mut self) {
        self.link = None;
        self.input.detach();
    }

    fn requests(&mut self) -> bool {
        for _ in 0..16 {
            if self.input.full() {
                return true;
            }
            let Some(link) = &mut self.link else {
                return false;
            };
            match link.next::<keeper::Request>() {
                Ok(Some(request)) => self.handle(request),
                Ok(None) if !link.closed() => return false,
                _ => {
                    self.detach();
                    return false;
                }
            }
        }
        true
    }

    fn handle(&mut self, request: keeper::Request) {
        match request {
            keeper::Request::Input(bytes) if !bytes.is_empty() && !self.terminating => {
                self.input.push(bytes, false);
            }
            keeper::Request::Input(_) => {}
            keeper::Request::Write(bytes)
                if !bytes.is_empty() && !self.terminating && self.exit.is_none() =>
            {
                self.input.push(bytes, true);
            }
            keeper::Request::Write(_) => {
                self.emit(keeper::Event::Fault(protocol::Failure::Unavailable.into()));
            }
            keeper::Request::Resize { columns, rows } => {
                if let Some(size) = Size::new(columns, rows)
                    && let Err(error) = self.process.resize(size)
                {
                    self.emit(keeper::Event::Fault(fault(error)));
                }
            }
            #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
            keeper::Request::Context => {
                if let Err(error) = self.probe.start(self.process.probe()) {
                    self.emit(keeper::Event::Context(Err(error.into())));
                }
            }
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            keeper::Request::Context => {
                let result = self
                    .process
                    .context()
                    .map_err(fault)
                    .and_then(crate::host::foreground::translate);
                self.emit(keeper::Event::Context(result));
            }
            keeper::Request::Terminate => {
                self.terminating = true;
                self.input = Input::default();
                if let Err(error) = self.process.retire() {
                    self.emit(keeper::Event::Fault(fault(error)));
                }
            }
        }
    }

    fn write(&mut self) {
        for _ in 0..16 {
            let Some(bytes) = self.input.front(self.congested()) else {
                return;
            };
            match self.process.write(bytes) {
                Ok(Transfer::Bytes(0) | Transfer::Eof) => {
                    let report = self.input.receipts();
                    self.input = Input::default();
                    if report {
                        self.emit(keeper::Event::Fault(protocol::Failure::Unavailable.into()));
                    }
                    return;
                }
                Ok(Transfer::Bytes(count)) => {
                    if let Some(event) = self.input.complete(count) {
                        self.emit(event);
                    }
                }
                Ok(Transfer::Pending) => return,
                Err(error) => {
                    self.input = Input::default();
                    self.emit(keeper::Event::Fault(fault(error)));
                    return;
                }
            }
        }
    }

    fn observe(&mut self) {
        match self.process.observe() {
            Ok(Some(exit)) if self.exit.is_none() => {
                self.exit = Some(exit);
                self.emit(keeper::Event::Exit(convert(exit)));
            }
            Ok(_) => {}
            Err(error) => self.emit(keeper::Event::Fault(fault(error))),
        }
    }

    fn flush(&mut self) {
        if let Some(link) = &mut self.link {
            let open = link.flush().unwrap_or(false) && !link.closed();
            if !open {
                self.detach();
            }
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn accept(socket: &mut Socket) -> io::Result<Option<Pipe>> {
    match socket.listener.accept() {
        Ok((stream, _)) => {
            if peer(&stream).is_err() {
                return Ok(None);
            }
            Ok(Some(Pipe::stream(stream)?))
        }
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
fn accept(socket: &mut Socket) -> io::Result<Option<Pipe>> {
    let Some(handle) = socket.accept()? else {
        return Ok(None);
    };
    Ok(Some(Pipe::duplex(Duplex::new(handle)?)))
}

fn convert(exit: pty::Exit) -> keeper::Exit {
    keeper::Exit {
        code: exit.code,
        signal: exit.signal,
    }
}

fn fault(error: pty::Failure) -> Fault {
    crate::host::effects::fault(error)
}
