use protocol::wire::{self, keeper};
use serde::Serialize;
use std::{collections::VecDeque, io};

pub(super) enum Step {
    Output(usize),
    Event(keeper::Event),
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
};

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
use crate::ipc::windows::duplex::Duplex;

pub(super) struct Pipe {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    inner: UnixStream,
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    inner: Duplex,
    incoming: Vec<u8>,
    outgoing: VecDeque<u8>,
    closed: bool,
}

impl Pipe {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn stream(stream: UnixStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            inner: stream,
            incoming: Vec::new(),
            outgoing: VecDeque::new(),
            closed: false,
        })
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn duplex(duplex: Duplex) -> Self {
        Self {
            inner: duplex,
            incoming: Vec::new(),
            outgoing: VecDeque::new(),
            closed: false,
        }
    }

    pub fn send<T: wire::Pack>(&mut self, value: &T) -> io::Result<()> {
        let frame = wire::encode(value, keeper::LIMIT).map_err(crate::ipc::error)?;
        self.outgoing.extend(frame);
        Ok(())
    }

    pub fn legacy<T: Serialize>(&mut self, value: &T) -> io::Result<()> {
        let frame = wire::legacy(value, keeper::LIMIT).map_err(crate::ipc::error)?;
        self.outgoing.extend(frame);
        Ok(())
    }

    pub fn request(&mut self, value: &keeper::Request, binary: bool) -> io::Result<()> {
        if binary {
            self.send(value)
        } else {
            self.legacy(value)
        }
    }

    pub fn output(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.raw(keeper::OUTPUT, bytes)
    }

    pub fn input(&mut self, bytes: &[u8], binary: bool, receipt: bool) -> io::Result<()> {
        if receipt {
            return if binary {
                self.raw(keeper::WRITE, bytes)
            } else {
                self.legacy(&keeper::Request::Write(bytes.to_vec()))
            };
        }
        if !binary {
            return self.legacy(&keeper::Request::Input(bytes.to_vec()));
        }
        self.raw(keeper::INPUT, bytes)
    }

    fn raw(&mut self, tag: u8, bytes: &[u8]) -> io::Result<()> {
        let length = 2usize.saturating_add(bytes.len());
        if length > keeper::LIMIT {
            return Err(crate::ipc::error(protocol::Failure::Payload));
        }
        self.outgoing.reserve(4 + length);
        self.outgoing.extend((length as u32).to_be_bytes());
        self.outgoing.push_back(wire::MAGIC);
        self.outgoing.push_back(tag);
        self.outgoing.extend(bytes);
        Ok(())
    }

    pub fn idle(&self) -> bool {
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        if self.inner.writing() {
            return false;
        }
        self.outgoing.is_empty()
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn event(&self, read: bool) -> rustix::event::PollFd<'_> {
        use rustix::event::{PollFd, PollFlags};
        let mut flags = PollFlags::empty();
        flags.set(PollFlags::IN, read);
        flags.set(PollFlags::OUT, !self.idle());
        PollFd::new(&self.inner, flags)
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn wait(&self, timeout: std::time::Duration) -> io::Result<()> {
        crate::ipc::poll(&mut [self.event(true)], Some(timeout))?;
        Ok(())
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn wait(&self, timeout: std::time::Duration) -> io::Result<()> {
        if !self.ready() {
            let mut events = Vec::new();
            self.events(&mut events);
            crate::ipc::windows::wait::wait(&events, Some(timeout))?;
        }
        Ok(())
    }

    pub fn buffered(&self) -> bool {
        self.incoming.get(..4).is_some_and(|header| {
            let length = u32::from_be_bytes(header.try_into().unwrap()) as usize;
            length == 0 || length > keeper::LIMIT || self.incoming.len() >= 4 + length
        })
    }

    pub fn congested(&self) -> bool {
        self.outgoing.len() >= 4 * super::ring::CAPACITY
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.incoming.clear();
        self.outgoing.clear();
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn ready(&self) -> bool {
        let writing = !self.inner.writing() && !self.outgoing.is_empty();
        self.buffered() || self.inner.ready() || writing
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn events(&self, target: &mut Vec<*mut std::ffi::c_void>) {
        self.inner.events(target);
    }

    pub fn flush(&mut self) -> io::Result<bool> {
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        {
            if let Err(error) = self.inner.flush() {
                self.closed = true;
                return Err(error);
            }
            if self.inner.broken() {
                self.closed = true;
                return Ok(false);
            }
        }
        while !self.outgoing.is_empty() {
            let slice = self.outgoing.as_slices().0;
            let limit = slice.len().min(65_536);
            match self.inner.write(&slice[..limit]) {
                Ok(0) => {
                    self.closed = true;
                    return Ok(false);
                }
                Ok(count) => {
                    self.outgoing.drain(..count);
                }
                Err(error) if transient(&error) => return Ok(true),
                Err(_) => {
                    self.closed = true;
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    pub fn next<T: wire::Unpack>(&mut self) -> io::Result<Option<T>> {
        if let Some(item) = self.decode()? {
            return Ok(Some(item));
        }
        while self.fill()? {
            if let Some(item) = self.decode()? {
                return Ok(Some(item));
            }
        }
        self.decode()
    }

    pub fn pull(&mut self, target: &mut VecDeque<u8>, retain: bool) -> io::Result<Option<Step>> {
        if let Some(item) = self.step(target, retain)? {
            return Ok(Some(item));
        }
        while self.fill()? {
            if let Some(item) = self.step(target, retain)? {
                return Ok(Some(item));
            }
        }
        self.step(target, retain)
    }

    fn fill(&mut self) -> io::Result<bool> {
        let mut chunk = [0u8; 65_536];
        match self.read(&mut chunk) {
            Ok(0) => {
                self.closed = true;
                Ok(false)
            }
            Ok(count) => {
                self.incoming.extend_from_slice(&chunk[..count]);
                Ok(true)
            }
            Err(error) if transient(&error) => Ok(false),
            Err(_) => {
                self.closed = true;
                Ok(false)
            }
        }
    }

    fn frame(&mut self) -> io::Result<Option<usize>> {
        if self.incoming.len() < 4 {
            return Ok(None);
        }
        let length = u32::from_be_bytes(self.incoming[..4].try_into().unwrap()) as usize;
        if length == 0 || length > keeper::LIMIT {
            self.closed = true;
            return Err(io::Error::other("keeper frame exceeds bound"));
        }
        if self.incoming.len() < 4 + length {
            return Ok(None);
        }
        Ok(Some(length))
    }

    fn decode<T: wire::Unpack>(&mut self) -> io::Result<Option<T>> {
        let Some(length) = self.frame()? else {
            return Ok(None);
        };
        let item = wire::unpack(&self.incoming[4..4 + length]).map_err(crate::ipc::error)?;
        self.incoming.drain(..4 + length);
        Ok(Some(item))
    }

    fn step(&mut self, target: &mut VecDeque<u8>, retain: bool) -> io::Result<Option<Step>> {
        let Some(length) = self.frame()? else {
            return Ok(None);
        };
        let total = 4 + length;
        if length >= 2 && self.incoming[4] == wire::MAGIC && self.incoming[5] == keeper::OUTPUT {
            if retain {
                target.extend(&self.incoming[6..total]);
            }
            self.incoming.drain(..total);
            return Ok(Some(Step::Output(total)));
        }
        let event: keeper::Event =
            wire::unpack(&self.incoming[4..total]).map_err(crate::ipc::error)?;
        self.incoming.drain(..total);
        if let keeper::Event::Output(bytes) = event {
            if retain {
                target.extend(bytes);
            }
            return Ok(Some(Step::Output(total)));
        }
        Ok(Some(Step::Event(event)))
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

fn transient(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}
