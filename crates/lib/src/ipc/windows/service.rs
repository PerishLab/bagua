use super::{link::Link, security::random, socket::Socket};
use crate::Host;
use crate::ipc::metrics::Metrics;
use std::{
    collections::BTreeMap,
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use workspace::Id;

pub struct Service {
    socket: Socket,
    host: Host,
    links: BTreeMap<Id, Link>,
    drain: Option<Instant>,
    metrics: Metrics,
}

impl Service {
    pub fn bind(path: &Path) -> io::Result<Self> {
        Self::configured(path, crate::config::History::default())
    }

    pub fn configured(path: &Path, history: crate::config::History) -> io::Result<Self> {
        Self::identified(path, history, None)
    }

    pub fn identified(
        path: &Path,
        history: crate::config::History,
        identity: Option<protocol::wire::Image>,
    ) -> io::Result<Self> {
        history.check().map_err(crate::ipc::error)?;
        let mut scope = [0; 16];
        random(&mut scope)?;
        let mut instance = [0; 16];
        random(&mut instance)?;
        let socket = Socket::bind(path)?;
        let mut host = Host::identified(scope, history, identity)
            .map_err(crate::ipc::error)?
            .instanced(instance)
            .bound(path.to_path_buf());
        let now = crate::manifest::now();
        if let Some(manifest) = crate::manifest::take(path, now)? {
            host.restore(&manifest, now).map_err(crate::ipc::error)?;
        }
        Ok(Self {
            socket,
            host,
            links: BTreeMap::new(),
            drain: None,
            metrics: Metrics::default(),
        })
    }

    pub fn metrics(&mut self, observer: impl FnMut(protocol::wire::Telemetry) + Send + 'static) {
        self.metrics.observe(observer);
    }

    pub fn events(&mut self, observer: impl FnMut(crate::Event) + Send + 'static) {
        self.host.events(observer);
    }

    pub fn shell(&mut self, program: protocol::wire::Program, launch: bool) {
        self.host.baseline(program, launch);
    }

    pub fn keeper(&mut self, executable: std::path::PathBuf) {
        self.host.keeper(executable);
    }

    pub fn run(&mut self, stop: &AtomicBool) -> io::Result<()> {
        self.serve(stop, None)
    }

    pub fn serve(
        &mut self,
        stop: &AtomicBool,
        wake: Option<*mut std::ffi::c_void>,
    ) -> io::Result<()> {
        loop {
            let stopping = stop.load(Ordering::Relaxed);
            let running = self.step(stop)?;
            self.metrics.sample(|| self.host.telemetry());
            if !running {
                self.metrics.finish(self.host.telemetry());
                return Ok(());
            }
            if !stopping && stop.load(Ordering::Relaxed) {
                continue;
            }
            let wake = wake.filter(|_| !stopping);
            let fallback =
                (wake.is_none() && !stopping).then(|| Instant::now() + Duration::from_millis(250));
            self.wait(wake, fallback)?;
        }
    }

    pub fn step(&mut self, stop: &AtomicBool) -> io::Result<bool> {
        if stop.load(Ordering::Relaxed) {
            self.host.terminate().map_err(crate::ipc::error)?;
        }
        if !self.host.stopped() {
            self.accept()?;
        }
        self.pump(false)?;
        self.host.tick().map_err(crate::ipc::error)?;
        self.pump(true)?;
        if !self.host.stopped() {
            return Ok(true);
        }
        let deadline = self
            .drain
            .get_or_insert_with(|| Instant::now() + Duration::from_secs(2));
        let running = Instant::now() < *deadline
            && self
                .links
                .iter()
                .any(|(id, link)| !self.host.idle(*id) || link.writing());
        if !running {
            self.links.clear();
            self.host
                .outcome()
                .map_err(|fault| io::Error::other(format!("{}: {}", fault.code, fault.message)))?;
        }
        Ok(running)
    }

    fn pump(&mut self, flush: bool) -> io::Result<()> {
        let mut closed = Vec::new();
        for (id, link) in &mut self.links {
            let outcome = if flush {
                link.flush(&mut self.host, *id)
            } else {
                link.step(&mut self.host, *id)
            };
            match outcome {
                Ok(true) => {}
                Ok(false) => closed.push(*id),
                Err(error) => {
                    eprintln!("bagua connection {} closed: {error}", id.value());
                    closed.push(*id);
                }
            }
        }
        for id in closed {
            self.links.remove(&id);
            self.host.disconnect(id).map_err(crate::ipc::error)?;
        }
        Ok(())
    }

    fn wait(
        &mut self,
        wake: Option<*mut std::ffi::c_void>,
        fallback: Option<Instant>,
    ) -> io::Result<()> {
        if !self.host.stopped() && self.socket.ready() {
            return Ok(());
        }
        let mut handles = Vec::with_capacity(64);
        if !self.host.stopped()
            && let Some(event) = self.socket.event()
        {
            handles.push(event);
        }
        handles.extend(wake);
        let mut deadline = self
            .drain
            .into_iter()
            .chain(fallback)
            .chain(self.host.deadline())
            .chain(self.metrics.deadline())
            .min();
        for (&id, link) in &self.links {
            if link.ready(&self.host, id) {
                return Ok(());
            }
            link.events(&mut handles);
            deadline = deadline
                .into_iter()
                .chain(link.deadline(&self.host, id))
                .min();
        }
        if !self.host.wake(&mut handles) {
            let ready = super::wait::wait(
                &handles,
                deadline.map(|at| at.saturating_duration_since(Instant::now())),
            )?;
            self.host.waited(handles.len(), !ready);
        }
        Ok(())
    }

    fn accept(&mut self) -> io::Result<()> {
        for _ in 0..4 {
            let Some(handle) = self.socket.accept()? else {
                return Ok(());
            };
            let actor = match self.host.connect() {
                Ok(actor) => actor,
                Err(_) => continue,
            };
            let link = match Link::new(handle) {
                Ok(link) => link,
                Err(error) => {
                    self.host.disconnect(actor).map_err(crate::ipc::error)?;
                    return Err(error);
                }
            };
            self.links.insert(actor, link);
        }
        Ok(())
    }
}
