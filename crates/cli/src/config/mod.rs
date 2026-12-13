mod check;
mod decor;
mod launch;
mod report;
mod runtime;
#[cfg(test)]
mod tests;

use crate::{error::Error, options::Options};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) use launch::directory;

pub(crate) fn verify(program: &protocol::wire::Program) -> Result<(), Error> {
    launch::check(program)
}

pub(crate) fn strip(path: PathBuf) -> PathBuf {
    runtime::strip(path)
}

#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
))]
pub(crate) use runtime::sanitize;

pub(crate) struct Loaded {
    pub(crate) slot: Option<PathBuf>,
    path: Option<PathBuf>,
    explicit: bool,
    present: bool,
    config: bagua::config::Config,
    keys: client::Keys,
    decor: client::Decor,
    delay: Duration,
    environment: Option<PathBuf>,
    runtime: Option<PathBuf>,
    browser: bool,
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    ))]
    pub(crate) invocation: Option<crate::startup::Invocation>,
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    ))]
    pub(crate) notes: std::sync::Arc<crate::observation::Notes>,
}

pub(crate) fn launch(
    launch: &crate::options::Launch,
) -> Result<Option<protocol::wire::Program>, Error> {
    launch::resolve(launch)
}

pub(crate) fn validate(args: &Options) -> Result<(), Error> {
    if (args.take || args.observe)
        && !matches!(
            args.selected(),
            crate::options::Action::Enter { .. } | crate::options::Action::Connect { .. }
        )
    {
        return Err(Error::config(
            "--take and --observe require interactive enter or connect",
        ));
    }
    match args.selected() {
        crate::options::Action::Enter {
            name, launch: data, ..
        } => {
            if name.as_ref().is_some_and(|name| !workspace::valid(name)) {
                return Err(protocol::Failure::Workspace(workspace::Failure::Name).into());
            }
            launch(data)?;
            if data.executable.is_none() && data.cwd.as_deref().is_some_and(|cwd| !directory(cwd)) {
                return Err(Error::config(
                    "interactive default cwd: expected a bounded absolute path",
                ));
            }
        }
        crate::options::Action::Open { launch: data }
        | crate::options::Action::Connect { launch: data, .. } => {
            launch(data)?;
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn load(
    args: &Options,
    get: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Loaded, Error> {
    let mut loaded = discover(args, get)?;
    loaded.desktop(get);
    let pinned = loaded.explicit && loaded.config.host.socket.is_some();
    if !matches!(args.selected(), crate::options::Action::Capabilities)
        && args.socket.is_none()
        && !pinned
    {
        loaded.environment = runtime::environment(get)?;
        if loaded.environment.is_none() && loaded.config.host.socket.is_none() {
            loaded.runtime = runtime::path(get)?;
        }
    }
    Ok(loaded)
}

fn discover(args: &Options, get: &dyn Fn(&str) -> Option<OsString>) -> Result<Loaded, Error> {
    if args.bare {
        return Loaded::read(None, false);
    }
    if let Some(path) = &args.config {
        return Loaded::read(Some(std::path::absolute(path)?), true);
    }
    let path = home(get);
    if path.as_ref().is_some_and(|path| !path.is_absolute()) {
        return Err(Error::config(
            "configuration home must be an absolute directory",
        ));
    }
    Loaded::read(path, false)
}

#[cfg(not(windows))]
fn home(get: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    get("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            get("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })
        .map(|home| home.join("bagua/bagua.toml"))
}

#[cfg(windows)]
fn home(get: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    get("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            get("USERPROFILE")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join("AppData").join("Local"))
        })
        .map(|home| home.join("bagua").join("bagua.toml"))
}

impl Loaded {
    pub fn disabled() -> Self {
        Self::read(None, false).unwrap()
    }

    fn read(path: Option<PathBuf>, explicit: bool) -> Result<Self, Error> {
        let source = match path.as_deref().map(std::fs::metadata).transpose() {
            Ok(Some(metadata)) => {
                if !metadata.is_file() || metadata.len() > 65_536 {
                    return Err(Error::config(
                        "configuration source must be a regular file of at most 65536 bytes",
                    ));
                }
                path.as_deref()
            }
            Ok(None) => None,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !explicit => None,
            Err(error) => return Err(Error::config(format!("{}: {error}", display(&path)))),
        };
        let present = source.is_some();
        let config = bagua::config::Config::resolve(source, "BAGUA", &|_| None).map_err(fault)?;
        let (keys, delay) = check::check(&config)
            .map_err(|error| Error::config(format!("{}: {}", display(&path), error.message())))?;
        let decor = check::decor(&config)?;
        Ok(Self {
            slot: None,
            path,
            explicit,
            present,
            config,
            keys,
            decor,
            delay,
            environment: None,
            runtime: None,
            browser: false,
            #[cfg(any(
                all(target_os = "linux", target_arch = "x86_64"),
                all(target_os = "windows", target_arch = "x86_64")
            ))]
            invocation: None,
            #[cfg(any(
                all(target_os = "linux", target_arch = "x86_64"),
                all(target_os = "windows", target_arch = "x86_64")
            ))]
            notes: std::sync::Arc::default(),
        })
    }

    pub fn keys(&self) -> &client::Keys {
        &self.keys
    }
    pub fn decor(&self) -> &client::Decor {
        &self.decor
    }

    pub fn delay(&self) -> Duration {
        self.delay
    }

    pub fn history(&self) -> bagua::config::History {
        self.config.history
    }

    pub fn mouse(&self) -> client::Mouse {
        client::Mouse {
            enabled: self.config.mouse.enabled,
            resize: self.config.mouse.resize,
            drag: self.config.mouse.drag,
            release: self.config.mouse.release,
            modifier: client::Mouse::modifier(&self.config.mouse.modifier).unwrap(),
        }
    }

    pub fn workspace(&self) -> &bagua::config::Workspace {
        &self.config.workspace
    }

    pub fn shell(
        &self,
        environment: std::collections::BTreeMap<String, String>,
        cwd: String,
    ) -> protocol::wire::Program {
        let (executable, arguments, cwd) = match &self.config.shell {
            Some(shell) => (
                shell.executable.clone(),
                shell.arguments.clone(),
                shell.cwd.clone().unwrap_or(cwd),
            ),
            None => {
                let (executable, arguments) = runtime::shell(&environment);
                (executable, arguments, cwd)
            }
        };
        protocol::wire::Program {
            executable,
            arguments,
            cwd,
            environment,
        }
    }

    pub fn program(&self) -> Option<&protocol::wire::Program> {
        self.config.program.as_ref()
    }

    pub fn observer(&self) -> String {
        let bindings = &self.config.bindings;
        let prefix = self.prefix();
        let direct = bindings
            .direct
            .iter()
            .find(|(_, value)| *value == "acquire");
        let mapped = bindings
            .prefix
            .iter()
            .find(|(_, value)| *value == "acquire");
        let key = if let Some((key, _)) = direct {
            key.clone()
        } else if let Some((key, _)) = mapped {
            format!("{prefix} {key}")
        } else if !bindings.prefix.contains_key("a") {
            format!("{prefix} a")
        } else {
            return "Reconnected as Observer; acquire binding unavailable".into();
        };
        format!("Reconnected as Observer; press {key} to acquire control")
    }

    pub fn prefix(&self) -> &str {
        &self.config.client.prefix
    }

    pub fn source(&self) -> Option<&Path> {
        self.present.then_some(self.path.as_deref()).flatten()
    }

    pub fn reload(&mut self) -> Result<(), Error> {
        if self.path.is_none() {
            return Err(Error::config("no configuration source selected"));
        }
        let mut next = Self::read(self.path.clone(), true)?;
        next.environment = self.environment.clone();
        next.runtime = self.runtime.clone();
        next.browser = self.browser;
        next.slot = self.slot.clone();
        #[cfg(any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "windows", target_arch = "x86_64")
        ))]
        {
            next.invocation = self.invocation.clone();
            next.notes = self.notes.clone();
        }
        next.explicit = self.explicit;
        let mut startup = next.config.clone();
        startup.client = self.config.client.clone();
        startup.bindings = self.config.bindings.clone();
        startup.mouse = self.config.mouse.clone();
        startup.clipboard = self.config.clipboard.clone();
        startup.header = self.config.header.clone();
        startup.status = self.config.status.clone();
        if startup != self.config {
            return Err(Error::config(
                "host/shell/program/history/workspace/locus changes require a new invocation; running host and programs were not changed",
            ));
        }
        *self = next;
        Ok(())
    }
}

fn display(path: &Option<PathBuf>) -> String {
    path.as_deref()
        .unwrap_or(Path::new("<defaults>"))
        .display()
        .to_string()
}

fn fault(error: radicula_config::Error) -> Error {
    match error {
        radicula_config::Error::Parse { path, source } => Error::config(format!(
            "{}: {} at bytes {:?}",
            path.display(),
            source.message(),
            source.span()
        )),
        other => Error::config(other.to_string()),
    }
}
