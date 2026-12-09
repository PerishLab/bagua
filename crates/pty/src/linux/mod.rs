mod close;
mod foreground;
mod io;
mod spawn;

use crate::{Exit, Failure, Launch, Metrics, Stage, Status, metrics::Stats};
use std::{
    os::{fd::OwnedFd, unix::process::ExitStatusExt},
    process::Child,
    time::Instant,
};

pub struct Process {
    master: Option<OwnedFd>,
    child: Option<Child>,
    pidfd: Option<OwnedFd>,
    id: u32,
    exit: Option<Exit>,
    deadline: Option<Instant>,
    forced: bool,
    metrics: Stats,
}

impl Process {
    pub fn context(&self) -> Result<crate::Foreground, Failure> {
        let started = Instant::now();
        let result = foreground::read(self).map_err(|error| Failure::io(Stage::Inspect, error));
        self.metrics.probe(started.elapsed());
        result
    }

    pub fn metrics(&self) -> Metrics {
        self.metrics.snapshot()
    }

    pub fn spawn(launch: Launch) -> Result<Self, Failure> {
        spawn::start(launch)
    }
    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn status(&self) -> Status {
        Status {
            exit: self.exit,
            io: self.master.is_some(),
            closing: self.deadline.is_some() && self.exit.is_none(),
        }
    }

    pub fn observe(&mut self) -> Result<Option<Exit>, Failure> {
        self.collect()?;
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
            && !self.forced
        {
            self.force()?;
            self.collect()?;
        }
        Ok(self.exit)
    }

    fn collect(&mut self) -> Result<(), Failure> {
        let Some(child) = &mut self.child else {
            return Ok(());
        };
        if let Some(status) = child
            .try_wait()
            .map_err(|error| Failure::io(Stage::Wait, error))?
        {
            self.exit = Some(Exit {
                code: status.code(),
                signal: status.signal(),
            });
            self.child = None;
            self.pidfd = None;
            self.deadline = None;
        }
        Ok(())
    }

    pub fn events<'a>(
        &'a self,
        target: &mut Vec<rustix::event::PollFd<'a>>,
        write: bool,
        read: bool,
    ) {
        use rustix::event::{PollFd, PollFlags};
        if let Some(master) = &self.master
            && (read || write)
        {
            let mut interest = if read {
                PollFlags::IN
            } else {
                PollFlags::empty()
            };
            if write {
                interest |= PollFlags::OUT;
            }
            target.push(PollFd::new(master, interest));
        }
        if let Some(pidfd) = &self.pidfd {
            target.push(PollFd::new(pidfd, PollFlags::IN));
        }
    }

    pub fn deadline(&self) -> Option<Instant> {
        let fallback = (self.child.is_some() && self.pidfd.is_none())
            .then(|| Instant::now() + std::time::Duration::from_millis(100));
        self.deadline
            .filter(|_| !self.forced)
            .into_iter()
            .chain(fallback)
            .min()
    }

    fn master(&self) -> Result<&OwnedFd, Failure> {
        self.master.as_ref().ok_or(Failure::Closed)
    }
}
