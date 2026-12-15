use protocol::{
    Request,
    wire::{self, Decoder, Message},
};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    os::unix::net::UnixStream,
};

pub struct Channel {
    stream: UnixStream,
    decoder: Decoder,
    queue: VecDeque<(Vec<u8>, usize)>,
    bytes: usize,
}

impl Channel {
    pub(super) fn new(stream: UnixStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            decoder: Decoder::new(wire::FRAME),
            queue: VecDeque::new(),
            bytes: 0,
        })
    }

    pub fn send(&mut self, request: &Request) -> io::Result<()> {
        let bytes = wire::encode(request, wire::REQUEST).map_err(super::error)?;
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

    pub fn event(&self) -> rustix::event::PollFd<'_> {
        use rustix::event::{PollFd, PollFlags};
        let mut flags = PollFlags::IN;
        if !self.queue.is_empty() {
            flags |= PollFlags::OUT;
        }
        PollFd::new(&self.stream, flags)
    }

    pub fn receive(&mut self) -> io::Result<Option<Message>> {
        let mut bytes = [0; 65_536];
        loop {
            if let Some(message) = self.decoder.take().map_err(super::error)? {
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
                Ok(count) => self.decoder.push(&bytes[..count]).map_err(super::error)?,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(error) => return Err(error),
            }
        }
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
    #[test]
    fn fragments() {
        let (stream, mut peer) = UnixStream::pair().unwrap();
        rustix::net::sockopt::set_socket_send_buffer_size(&peer, 262_144).unwrap();
        let mut channel = Channel::new(stream).unwrap();
        let message = Message::Finished {
            request: 1,
            result: Err(wire::Fault {
                code: "test".into(),
                message: "x".repeat(150_000),
            }),
        };
        let frame = wire::encode(&message, wire::FRAME).unwrap();
        peer.write_all(&frame[..17]).unwrap();
        assert!(channel.receive().unwrap().is_none());
        peer.write_all(&frame[17..]).unwrap();
        assert_eq!(channel.receive().unwrap(), Some(message));
    }

    #[test]
    fn retention() {
        let (stream, mut peer) = UnixStream::pair().unwrap();
        rustix::net::sockopt::set_socket_send_buffer_size(&stream, 262_144).unwrap();
        let mut channel = Channel::new(stream).unwrap();
        let command = protocol::Command::Send {
            pane: workspace::Id::new(1).unwrap(),
            input: protocol::Input::Text("x".repeat(100_000)),
        };
        let request = Request::new(command);
        channel.send(&request).unwrap();
        channel.send(&request).unwrap();
        channel.flush().unwrap();
        let mut bytes = [0; 65_536];
        peer.read_exact(&mut bytes).unwrap();
        assert_eq!(
            channel.send(&request).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }
}
