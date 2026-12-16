use super::Runner;

impl Runner {
    pub fn endpoint(mut self, path: std::path::PathBuf) -> Self {
        self.endpoint = Some(path);
        self
    }

    pub fn scoped(mut self, scope: Option<locus::Context>) -> Self {
        self.scope = scope;
        self
    }

    pub(crate) fn configure(mut self, mut config: crate::config::Loaded) -> Self {
        self.image = config
            .invocation
            .take()
            .map(|invocation| invocation.image)
            .or_else(|| {
                config
                    .slot
                    .as_deref()
                    .and_then(|path| crate::startup::image(path).ok())
            });
        self.config = config;
        self.delay();
        self
    }

    fn delay(&mut self) {
        self.keyboard.delay(self.config.delay());
        self.app
            .preferences(self.config.mouse(), self.config.clipboard());
        self.app.decorate(self.config.decor().clone());
        self.header = None;
        self.size = (0, 0);
    }

    pub(super) fn reload(&mut self) {
        match self.config.reload() {
            Ok(()) => {
                self.delay();
                self.app
                    .status("Configuration reloaded; host and programs preserved");
            }
            Err(error) => self
                .app
                .error(format!("Configuration unchanged: {}", error.message())),
        }
    }

    pub(super) fn recoverable(&self) -> bool {
        self.leaving.is_none() && self.restarting && self.endpoint.is_some()
    }

    pub(super) fn exchange(&mut self) -> Result<bool, crate::error::Error> {
        self.channel.flush()?;
        for _ in 0..8 {
            let Some(message) = self.channel.receive()? else {
                return Ok(false);
            };
            self.receive(message)?;
        }
        Ok(true)
    }

    pub(super) fn rejoin(
        &mut self,
        terminal: &mut client::Terminal,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<bool, crate::error::Error> {
        let Some(endpoint) = self.endpoint.clone() else {
            return Ok(false);
        };
        let name = self.app.name();
        let target = self.app.target();
        self.jobs.clear();
        self.started.clear();
        self.launches.clear();
        self.intents.clear();
        self.staged = 0;
        self.queue.clear();
        self.wheel = None;
        self.bytes = 0;
        self.fence = None;
        self.watermark = None;
        self.recovery = None;
        self.header = None;
        self.leader = false;
        self.keyboard = client::Keyboard::default();
        self.keyboard.delay(self.config.delay());
        self.routing = super::routing::Routing::default();
        let size = terminal.size().unwrap_or(self.size);
        let reserved = self.config.decor().status.rows();
        let spec = super::super::reconnect::Spec {
            endpoint: &endpoint,
            name: name.as_deref(),
            target,
            size,
            reserved,
            image: self.image,
            config: &self.config,
            previous: self.handoff.then(|| self.app.host()).flatten(),
            owner: self.app.controller().then(|| self.app.actor()),
        };
        let Some(rejoined) =
            super::super::reconnect::attempt(&spec, &mut self.app, terminal, stop)?
        else {
            return Ok(false);
        };
        if let Some(command) = rejoined.successor {
            self.successor = Some(command);
            return Ok(false);
        }
        self.handoff = false;
        self.channel = rejoined.channel;
        self.next = rejoined.next;
        self.restarting = false;
        self.app.reset(rejoined.actor, rejoined.session);
        self.app.instance(rejoined.instance);
        self.app.drift(rejoined.drift);
        self.app.isolated(rejoined.isolated);
        self.app.qualified(rejoined.qualified);
        self.app.catalog(rejoined.snapshot)?;
        super::super::reconnect::notice(&mut self.app, &self.config);
        Ok(true)
    }
}
