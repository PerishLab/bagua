use super::Server;
use std::{
    io,
    time::{Duration, Instant},
};

impl Server {
    fn deadline(&self) -> Option<Duration> {
        self.drain
            .into_iter()
            .chain(self.process.deadline())
            .min()
            .map(|at| at.saturating_duration_since(Instant::now()))
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(super) fn wait(&self) -> io::Result<()> {
        use rustix::event::{PollFd, PollFlags};
        let mut events = vec![PollFd::new(&self.socket.listener, PollFlags::IN)];
        if let Some(link) = &self.link {
            let read = !self.input.full();
            if read && link.buffered() {
                return Ok(());
            }
            events.push(link.event(read));
        }
        let writing = self.input.front(self.congested()).is_some();
        self.process.events(&mut events, writing, self.readable());
        crate::ipc::poll(&mut events, self.deadline())?;
        Ok(())
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub(super) fn wait(&self) -> io::Result<()> {
        let writing = self.input.front(self.congested()).is_some();
        let readable = self.readable() && self.process.readable();
        let writable = writing && self.process.writable();
        let connected = self.socket.ready()
            || (!self.input.full() && self.link.as_ref().is_some_and(super::Pipe::ready));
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
