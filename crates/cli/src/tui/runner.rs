#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod checks;
mod decor;
mod dispatch;
mod flow;
mod foreground;
mod input;
mod intent;
mod recovery;
mod reload;
mod routing;
use super::queue::{Queued, weight};
use crate::error::Error;
use bagua::ipc::Channel;
use client::{App, Gesture, Terminal};
use crossterm::event::Event;
use flow::refresh::{Presentation, Resize};
use protocol::{
    Command, Failure, Request,
    wire::{Message, Program},
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use workspace::{Id, Operation};

enum Job {
    Mount(String),
    Ordinary,
    Resize,
    Header {
        refused: bool,
    },
    Metadata {
        pane: Id,
        at: Instant,
        received: bool,
    },
    Spawn(Option<String>),
    Start(Id),
    Resolve {
        pane: Id,
        command: Command,
    },
    Inspect(Id),
}

pub(super) struct Runner {
    channel: Channel,
    scope: Option<locus::Context>,
    pub(super) app: App,
    next: u64,
    program: Option<Program>,
    jobs: BTreeMap<u64, Job>,
    started: BTreeSet<Id>,
    launches: VecDeque<(Id, Option<String>)>,
    leader: bool,
    intents: VecDeque<routing::Deferred>,
    routing: routing::Routing,
    staged: usize,
    fence: Option<intent::Fence>,
    watermark: Option<u64>,
    recovery: Option<recovery::Recovery>,
    header: Option<(u64, bool, workspace::Edge)>,
    suspended: bool,
    keyboard: client::Keyboard,
    size: (u16, u16),
    resized: Option<Resize>,
    pub(super) queue: VecDeque<Queued>,
    pub(super) bytes: usize,
    leaving: Option<Instant>,
    pub(super) config: crate::config::Loaded,
    browser: input::Browser,
    endpoint: Option<std::path::PathBuf>,
    image: Option<protocol::wire::Image>,
    restarting: bool,
    activity: Option<Instant>,
    counts: [u64; 4],
    measured: client::Metrics,
}

impl Runner {
    pub fn new(channel: Channel, app: App, next: u64, program: Option<Program>) -> Self {
        Self {
            channel,
            scope: None,
            app,
            next,
            program,
            jobs: BTreeMap::new(),
            started: BTreeSet::new(),
            launches: VecDeque::new(),
            leader: false,
            intents: VecDeque::new(),
            routing: routing::Routing::default(),
            staged: 0,
            fence: None,
            watermark: None,
            recovery: None,
            header: None,
            suspended: false,
            keyboard: client::Keyboard::default(),
            size: (0, 0),
            resized: None,
            queue: VecDeque::new(),
            bytes: 0,
            leaving: None,
            config: crate::config::Loaded::disabled(),
            browser: input::Browser::default(),
            endpoint: None,
            image: None,
            restarting: false,
            activity: None,
            counts: [0; 4],
            measured: client::Metrics::default(),
        }
    }

    pub fn endpoint(mut self, path: std::path::PathBuf) -> Self {
        self.endpoint = Some(path);
        self
    }

    pub fn scoped(mut self, scope: Option<locus::Context>) -> Self {
        self.scope = scope;
        self
    }

    pub fn run(
        &mut self,
        terminal: &mut Terminal,
        stop: &AtomicBool,
        signals: &crate::serve::Signals,
    ) -> Result<(), Error> {
        let result = self.drive(terminal, stop, signals);
        if result.is_ok() {
            self.measure(terminal);
        }
        crate::observation::event::Scope(self.scope.as_ref()).closing(
            [
                self.jobs.len(),
                self.intents.len(),
                self.queue.len(),
                self.launches.len(),
            ],
            result.is_ok(),
        );
        result
    }

    fn drive(
        &mut self,
        terminal: &mut Terminal,
        stop: &AtomicBool,
        signals: &crate::serve::Signals,
    ) -> Result<(), Error> {
        let mut presentation = Presentation::new(Instant::now() - Duration::from_secs(1));
        while !stop.load(Ordering::Relaxed) {
            self.recover()?;
            self.browser.reap();
            self.app.tick(Instant::now(), std::time::SystemTime::now());
            self.copies(terminal);
            if self.app.done() && self.leaving.is_none() {
                self.leaving = Some(Instant::now());
            }
            if self.leaving.is_some() && self.settled() {
                break;
            }
            if self
                .leaving
                .is_some_and(|started| started.elapsed() >= Duration::from_secs(10))
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "detaching with unfinished operations; inspect host state",
                )
                .into());
            }
            let incoming = match self.exchange() {
                Ok(more) => more,
                Err(error) => {
                    if !self.recoverable() {
                        return Err(error);
                    }
                    if !self.rejoin(terminal, stop)? {
                        break;
                    }
                    continue;
                }
            };
            let sequence = self.next;
            self.release();
            self.pending()?;
            let input = self.leaving.is_none() && self.input(terminal, &mut presentation)?;
            self.release();
            self.drain()?;
            let resized = terminal.resized();
            if self.size == (0, 0) {
                self.viewport(terminal.size()?);
                self.resized = None;
                self.report()?;
            } else if resized {
                self.resize(terminal.size()?);
            }
            self.sizing()?;
            self.pending()?;
            self.channel.flush()?;
            if self.app.dirty() && !self.suspended && self.cadence(&presentation).is_zero() {
                terminal.present(self.app.paint()?)?;
                self.counts[2] = self.counts[2].saturating_add(u64::from(self.app.projecting()));
                self.app.clean();
                presentation.paint(self.size, Instant::now());
            }
            self.copies(terminal);
            terminal.flush()?;
            if self.activity.is_some_and(|at| Instant::now() >= at) {
                self.measure(terminal);
            }
            if self.leaving.is_some() && self.settled() {
                break;
            }
            let progressed = incoming || input || self.next != sequence;
            let ready = progressed || self.buffered(Instant::now());
            let closed = self.leaving.is_none() && self.app.done();
            let copying = self.app.copying().is_some() && !terminal.writing();
            if !ready && !closed && !copying {
                self.pause(terminal, &presentation, signals)?;
            }
        }
        self.copies(terminal);
        if self.app.copying().is_some() {
            return Err(std::io::Error::other(
                "clipboard effects remain unadmitted; OS clipboard unknown",
            )
            .into());
        }
        Ok(())
    }

    fn copies(&mut self, terminal: &mut Terminal) {
        while let Some(copy) = self.app.copying() {
            if !terminal.copy(copy) {
                break;
            }
            self.app.copied();
        }
    }

    fn receive(&mut self, message: Message) -> Result<(), Error> {
        self.observed(&message);
        if self.mounted(&message)? {
            return Ok(());
        }
        if self.metadata(&message)? {
            return Ok(());
        }
        if self.synchronizing(&message)? {
            return Ok(());
        }
        let rejected = self.rejected(&message);
        let refusal = self.settlement(&message);
        if let Message::Context {
            request,
            pane,
            state,
        } = &message
        {
            self.described(*request, *pane, state)?;
        }
        if let Message::Reply(reply) = &message {
            self.replied(reply)?;
        }
        if let Message::Finished { request, result } = &message {
            if matches!(self.jobs.get(request), Some(Job::Resolve { .. })) {
                if result.is_ok() {
                    return Err(Failure::Payload.into());
                }
                self.refused(*request);
            }
            match (self.jobs.get(request), result) {
                (Some(Job::Start(pane)), Ok(())) => {
                    self.started.insert(*pane);
                }
                (Some(Job::Start(pane)), Err(fault)) => {
                    self.app.reported(*pane, fault.clone());
                }
                _ => {}
            }
            self.jobs.remove(request);
        }
        if let Message::Catalog(snapshot) = &message {
            self.started.retain(|id| {
                snapshot
                    .sessions()
                    .flat_map(|session| session.windows())
                    .flat_map(|window| window.panes())
                    .any(|pane| pane.id() == *id && pane.state() == workspace::State::Pending)
            });
        }
        if matches!(message, Message::Lifecycle(_)) {
            self.restarting = true;
        }
        if matches!(
            message,
            Message::Screen { .. } | Message::Patch { .. } | Message::History { .. }
        ) {
            self.active();
        }
        self.app.accept(message)?;
        if rejected {
            self.app
                .status("Header reservation refused; application layout unchanged");
        } else if let Some(reason) = refusal {
            self.resolve(reason);
        }
        Ok(())
    }

    fn settled(&self) -> bool {
        if self.app.copying().is_some() {
            return false;
        }
        match (
            self.queue.front(),
            self.jobs.first_key_value(),
            self.intents.front(),
        ) {
            (None, None, None) => self.gate() == intent::Gate::Open,
            _ => false,
        }
    }
}
