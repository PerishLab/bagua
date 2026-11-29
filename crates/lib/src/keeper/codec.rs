use protocol::wire::{self, keeper};
use serde::{Serialize, de::DeserializeOwned};
use std::{collections::VecDeque, io};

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

    pub fn send<T: Serialize>(&mut self, value: &T) -> io::Result<()> {
        let frame = wire::encode(value, keeper::LIMIT).map_err(crate::ipc::error)?;
        self.outgoing.extend(frame);
        Ok(())
    }

    pub fn idle(&self) -> bool {
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        if self.inner.writing() {
            return false;
        }
        self.outgoing.is_empty()
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn ready(&self) -> bool {
        self.inner.ready() || (!self.inner.writing() && !self.outgoing.is_empty())
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn events(&self, target: &mut Vec<*mut std::ffi::c_void>) {
        self.inner.events(target);
    }

    pub fn flush(&mut self) -> io::Result<bool> {
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        self.inner.flush()?;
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

    pub fn next<T: DeserializeOwned>(&mut self) -> io::Result<Option<T>> {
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

    fn decode<T: DeserializeOwned>(&mut self) -> io::Result<Option<T>> {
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
        let item =
            serde_json::from_slice(&self.incoming[4..4 + length]).map_err(io::Error::other)?;
        self.incoming.drain(..4 + length);
        Ok(Some(item))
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
