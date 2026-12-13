#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod probe;

use super::{codec::Pipe, ring::Ring};
use protocol::wire::{Fault, keeper};
use pty::{CHUNK, Process, Size, Transfer};
use std::{
    collections::VecDeque,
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
        input: VecDeque::new(),
        eof: false,
        exit: None,
        terminating: false,
        drain: None,
        joining: Some(Instant::now() + Duration::from_secs(5)),
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        probe: probe::Probe::default(),
    };
    while server.step()? {
        server.wait()?;
    }
    Ok(())
}

struct Server {
    socket: Socket,
    process: Process,
    pane: u64,
    instance: [u8; 16],
    ring: Ring,
    link: Option<Pipe>,
    input: VecDeque<Vec<u8>>,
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
        self.pump();
        self.requests();
        self.write();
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
        if self.exit.is_none() || (!self.eof && !self.terminating) {
            return Ok(true);
        }
        if let Some(joining) = self.joining {
            self.drain = Some(joining);
            return Ok(Instant::now() < joining);
        }
        let deadline = self
            .drain
            .get_or_insert_with(|| Instant::now() + Duration::from_secs(2));
        let pending = self.link.as_ref().is_some_and(|link| !link.idle());
        Ok(Instant::now() < *deadline && pending)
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
        self.link = Some(link);
        self.joining = None;
        self.drain = None;
        Ok(())
    }

    fn pump(&mut self) {
        if !self.readable() {
            return;
        }
        let mut buf = [0u8; CHUNK];
        for _ in 0..16 {
            if !self.readable() {
                break;
            }
            match self.process.read(&mut buf) {
                Ok(Transfer::Bytes(count)) => {
                    let chunk = &buf[..count];
                    self.ring.push(chunk);
                    if let Some(link) = &mut self.link {
                        let _ = link.output(chunk);
                    }
                }
                Ok(Transfer::Pending) => break,
                Ok(Transfer::Eof) => {
                    self.eof = true;
                    self.emit(keeper::Event::Eof);
                    break;
                }
                Err(error) => {
                    self.emit(keeper::Event::Fault(fault(error)));
                    break;
                }
            }
        }
    }

    fn readable(&self) -> bool {
        !self.eof && !self.terminating && !self.link.as_ref().is_some_and(Pipe::congested)
    }

    fn requests(&mut self) {
        let mut items = Vec::new();
        if let Some(link) = &mut self.link {
            while let Ok(Some(request)) = link.next::<keeper::Request>() {
                items.push(request);
            }
            if link.closed() {
                self.link = None;
            }
        }
        for request in items {
            self.handle(request);
        }
    }

    fn handle(&mut self, request: keeper::Request) {
        match request {
            keeper::Request::Input(bytes) if !bytes.is_empty() && !self.terminating => {
                self.input.push_back(bytes);
            }
            keeper::Request::Input(_) => {}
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
                self.input.clear();
                if let Err(error) = self.process.retire() {
                    self.emit(keeper::Event::Fault(fault(error)));
                }
            }
        }
    }

    fn write(&mut self) {
        while let Some(front) = self.input.front_mut() {
            match self.process.write(front) {
                Ok(Transfer::Bytes(count)) if count >= front.len() => {
                    self.input.pop_front();
                }
                Ok(Transfer::Bytes(count)) => {
                    front.drain(..count);
                }
                Ok(Transfer::Pending) => break,
                Ok(Transfer::Eof) => {
                    self.input.clear();
                    break;
                }
                Err(error) => {
                    self.input.clear();
                    self.emit(keeper::Event::Fault(fault(error)));
                    break;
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
                self.link = None;
            }
        }
    }

    fn deadline(&self) -> Option<Duration> {
        self.drain
            .into_iter()
            .chain(self.process.deadline())
            .min()
            .map(|at| at.saturating_duration_since(Instant::now()))
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn wait(&self) -> io::Result<()> {
        use rustix::event::{PollFd, PollFlags};
        let mut events = vec![PollFd::new(&self.socket.listener, PollFlags::IN)];
        if let Some(link) = &self.link {
            if link.buffered() {
                return Ok(());
            }
            events.push(link.event(true));
        }
        self.process
            .events(&mut events, !self.input.is_empty(), self.readable());
        crate::ipc::poll(&mut events, self.deadline())?;
        Ok(())
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    fn wait(&self) -> io::Result<()> {
        let writing = !self.input.is_empty();
        let readable = self.readable() && self.process.readable();
        let writable = writing && self.process.writable();
        let connected = self.socket.ready() || self.link.as_ref().is_some_and(Pipe::ready);
        if readable || writable || connected {
            return Ok(());
        }
        let mut events = Vec::new();
        if let Some(event) = self.socket.event() {
            events.push(event);
        }
        if let Some(link) = &self.link {
            link.events(&mut events);
        }
        events.extend(self.probe.event());
        self.process.events(&mut events, writing, self.readable());
        crate::ipc::windows::wait::wait(&events, self.deadline())?;
        Ok(())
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
