use super::{duplex::Duplex, handle::Handle};
use protocol::{
    Request,
    wire::{self, Decoder, Message},
};
use std::{collections::VecDeque, io};

pub struct Channel {
    stream: Duplex,
    decoder: Decoder,
    queue: VecDeque<(Vec<u8>, usize)>,
    bytes: usize,
}

impl Channel {
    pub(super) fn new(handle: Handle) -> io::Result<Self> {
        Ok(Self {
            stream: Duplex::new(handle)?,
            decoder: Decoder::new(wire::FRAME),
            queue: VecDeque::new(),
            bytes: 0,
        })
    }

    pub fn send(&mut self, request: &Request) -> io::Result<()> {
        let bytes = wire::encode(request, wire::REQUEST).map_err(crate::ipc::error)?;
        if self.queue.len() >= 64 || self.bytes + bytes.len() > 262_144 {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "client transport budget full",
            ));
        }
        self.bytes += bytes.len();
        self.queue.push_back((bytes, 0));
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()?;
        let mut budget = 65_536usize;
        while budget > 0 {
            let Some((bytes, offset)) = self.queue.front_mut() else {
                break;
            };
            let length = (bytes.len() - *offset).min(budget);
            match self.stream.write(&bytes[*offset..*offset + length]) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "host connection closed",
                    ));
                }
                Ok(count) => {
                    *offset += count;
                    budget -= count;
                }
                Err(error) if transient(&error) => break,
                Err(error) => return Err(error),
            }
            if *offset == bytes.len() {
                self.bytes -= bytes.len();
                self.queue.pop_front();
            } else {
                break;
            }
        }
        Ok(())
    }

    pub fn receive(&mut self) -> io::Result<Option<Message>> {
        let mut bytes = [0; 65_536];
        loop {
            if let Some(message) = self.decoder.take().map_err(crate::ipc::error)? {
                return Ok(Some(message));
            }
            let length = self.decoder.room().min(bytes.len());
            match self.stream.read(&mut bytes[..length]) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "host connection closed",
                    ));
                }
                Ok(count) => self
                    .decoder
                    .push(&bytes[..count])
                    .map_err(crate::ipc::error)?,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(error) => return Err(error),
            }
        }
    }

    pub fn wait(
        &self,
        sources: &[*mut std::ffi::c_void],
        timeout: Option<std::time::Duration>,
    ) -> io::Result<()> {
        if self.stream.ready() || (!self.queue.is_empty() && !self.stream.writing()) {
            return Ok(());
        }
        let mut handles = sources.to_vec();
        self.stream.events(&mut handles);
        super::wait::wait(&handles, timeout)?;
        Ok(())
    }
}

fn transient(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::{Connection, secure, windows::socket::Socket};
    use std::time::{Duration, Instant};

    #[test]
    fn partial() {
        let directory = tempfile::tempdir().unwrap();
        secure(directory.path()).unwrap();
        let root = directory.path().canonicalize().unwrap();
        let path = root.join("partial.sock");
        let mut socket = Socket::bind(&path).unwrap();
        let mut channel = Connection::connect(&path).unwrap().channel().unwrap();
        let mut peer = Duplex::new(socket.accept().unwrap().unwrap()).unwrap();
        let message = Message::Finished {
            request: 2,
            result: Ok(()),
        };
        let frame = wire::encode(&message, wire::FRAME).unwrap();
        assert_eq!(peer.write(&frame[..8]).unwrap(), 8);
        let deadline = Instant::now() + Duration::from_secs(2);
        while channel.decoder.empty() {
            assert!(Instant::now() < deadline);
            assert!(channel.receive().unwrap().is_none());
            if channel.decoder.empty() {
                channel.wait(&[], Some(Duration::from_millis(50))).unwrap();
            }
        }
        let started = Instant::now();
        channel.wait(&[], Some(Duration::from_millis(30))).unwrap();
        assert!(started.elapsed() >= Duration::from_millis(20));
        assert_eq!(peer.write(&frame[8..]).unwrap(), frame.len() - 8);
        channel.wait(&[], Some(Duration::from_secs(2))).unwrap();
        assert_eq!(channel.receive().unwrap(), Some(message));
    }
}
