use crate::keeper::Client;
use protocol::wire::{self, keeper};
use std::{
    io,
    path::{Path, PathBuf},
    sync::mpsc,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use workspace::Id;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use crate::ipc::socket::Socket;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
};

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
use crate::ipc::windows::{duplex::Duplex, socket::Socket};

struct Link {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    inner: UnixStream,
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    inner: Duplex,
    incoming: Vec<u8>,
    closed: bool,
}

impl Link {
    fn accept(socket: &mut Socket) -> Self {
        let deadline = Instant::now() + Duration::from_secs(5);
        let inner = loop {
            assert!(Instant::now() < deadline);
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            if let Ok((stream, _)) = socket.listener.accept() {
                stream.set_nonblocking(true).unwrap();
                break stream;
            }
            #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
            if let Some(handle) = socket.accept().unwrap() {
                break Duplex::new(handle).unwrap();
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        Self {
            inner,
            incoming: Vec::new(),
            closed: false,
        }
    }

    fn send(&mut self, event: &keeper::Event) {
        let bytes = wire::encode(event, keeper::LIMIT).unwrap();
        let mut sent = 0;
        let deadline = Instant::now() + Duration::from_secs(2);
        while sent < bytes.len() && Instant::now() < deadline {
            match self.inner.write(&bytes[sent..]) {
                Ok(0) => return self.closed = true,
                Ok(count) => sent += count,
                Err(error) if transient(&error) => std::thread::sleep(Duration::from_millis(2)),
                Err(_) => return self.closed = true,
            }
        }
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        while self.inner.writing() && Instant::now() < deadline {
            let _ = self.inner.flush();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn pull(&mut self) -> Option<keeper::Request> {
        let header: [u8; 4] = self.incoming.get(..4)?.try_into().unwrap();
        let length = u32::from_be_bytes(header) as usize;
        let total = 4 + length;
        if self.incoming.len() < total {
            return None;
        }
        let request = if length >= 2
            && self.incoming[4] == wire::MAGIC
            && self.incoming[5] == keeper::INPUT
        {
            keeper::Request::Input(self.incoming[6..total].to_vec())
        } else {
            wire::unpack(&self.incoming[4..total]).unwrap()
        };
        self.incoming.drain(..total);
        Some(request)
    }

    fn read(&mut self, limit: Duration) -> Option<keeper::Request> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(request) = self.pull() {
                return Some(request);
            }
            if self.closed || Instant::now() >= deadline {
                return None;
            }
            let mut chunk = [0u8; 8192];
            match self.inner.read(&mut chunk) {
                Ok(0) => {
                    self.closed = true;
                    return self.pull();
                }
                Ok(count) => self.incoming.extend_from_slice(&chunk[..count]),
                Err(error) if transient(&error) => std::thread::sleep(Duration::from_millis(2)),
                Err(_) => {
                    self.closed = true;
                    return self.pull();
                }
            }
        }
    }
}

pub(super) struct Mock {
    endpoint: PathBuf,
    instance: [u8; 16],
    gate: mpsc::Sender<()>,
    requests: mpsc::Receiver<keeper::Request>,
    handle: JoinHandle<Vec<(u16, u16)>>,
}

impl Mock {
    pub(super) fn spawn(endpoint: PathBuf, pane: Id, instance: [u8; 16]) -> Self {
        let mut listener = Socket::bind(&endpoint).unwrap();
        let (gate, hold) = mpsc::channel();
        let (sender, requests) = mpsc::channel();
        let greeting = keeper::Event::Hello {
            version: keeper::VERSION,
            capabilities: keeper::Capability::current(),
            pane: pane.value(),
            instance,
            pid: 42,
            exited: None,
            receipt: false,
        };
        let handle = std::thread::spawn(move || {
            let mut first = Link::accept(&mut listener);
            first.send(&greeting);
            let _ = hold.recv_timeout(Duration::from_secs(5));
            let mut before = Vec::new();
            while let Some(request) = first.read(Duration::from_millis(50)) {
                if let keeper::Request::Resize { columns, rows } = request {
                    before.push((columns, rows));
                }
            }
            drop(first);
            let mut second = Link::accept(&mut listener);
            second.send(&greeting);
            while let Some(request) = second.read(Duration::from_secs(5)) {
                if sender.send(request).is_err() {
                    break;
                }
            }
            before
        });
        Self {
            endpoint,
            instance,
            gate,
            requests,
            handle,
        }
    }

    pub(super) fn attach(&self) -> Client {
        Client::attach(&self.endpoint, self.instance, Duration::from_secs(2)).unwrap()
    }

    pub(super) fn next(&self, limit: Duration) -> Option<keeper::Request> {
        self.requests.recv_timeout(limit).ok()
    }

    pub(super) fn release(&self) {
        let _ = self.gate.send(());
    }

    pub(super) fn finish(self) -> Vec<(u16, u16)> {
        self.handle.join().unwrap()
    }
}

pub(super) fn prepare(dir: &Path) -> PathBuf {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    crate::ipc::secure(dir).unwrap();
    dir.canonicalize().unwrap()
}

fn transient(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}
