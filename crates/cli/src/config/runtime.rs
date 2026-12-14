use super::Loaded;
use crate::{
    error::Error,
    options::{Action, Options},
};
use std::{collections::BTreeMap, ffi::OsString, path::PathBuf};

pub(super) fn environment(
    get: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Option<PathBuf>, Error> {
    let Some(value) = get("BAGUA_SOCKET").filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(Error::config(
            "BAGUA_SOCKET: default host socket must be absolute",
        ));
    }
    Ok(Some(path))
}

pub(crate) fn sanitize(
    pairs: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    let mut pairs: Vec<_> = pairs
        .into_iter()
        .filter(|(key, value)| {
            key.to_str().is_some_and(allowed)
                && value.to_str().is_some_and(|text| !text.contains('\0'))
        })
        .collect();
    pairs.push(("TERM".into(), "xterm-256color".into()));
    pairs
}

fn allowed(key: &str) -> bool {
    if key.is_empty() || key.contains(['=', '\0']) {
        return false;
    }
    let folded;
    let key = if cfg!(windows) {
        folded = key.to_ascii_uppercase();
        folded.as_str()
    } else {
        key
    };
    !matches!(
        key,
        "LOCUS_PARENT"
            | "SSH_CLIENT"
            | "SSH_CONNECTION"
            | "SSH_TTY"
            | "TERM"
            | "TERM_PROGRAM"
            | "TERM_PROGRAM_VERSION"
            | "NO_COLOR"
            | "COLORTERM"
            | "FORCE_COLOR"
            | "CLICOLOR"
            | "CLICOLOR_FORCE"
            | "VTE_VERSION"
            | "TMUX"
            | "TMUX_PANE"
            | "STY"
    ) && !["BAGUA_", "WT_", "WEZTERM_", "KITTY_", "ALACRITTY_"]
        .iter()
        .any(|prefix| key.starts_with(prefix))
}

#[cfg(not(windows))]
pub(super) fn path(get: &dyn Fn(&str) -> Option<OsString>) -> Result<Option<PathBuf>, Error> {
    for key in ["XDG_RUNTIME_DIR", "XDG_STATE_HOME", "HOME"] {
        let Some(value) = get(key).filter(|value| !value.is_empty()) else {
            continue;
        };
        let mut root = PathBuf::from(value);
        if !root.is_absolute() {
            return Err(Error::config(format!(
                "{key}: default host directory must be absolute"
            )));
        }
        if key == "HOME" {
            root = root.join(".local/state");
        }
        return Ok(Some(root.join("bagua/host.sock")));
    }
    Ok(None)
}

#[cfg(windows)]
pub(super) fn path(get: &dyn Fn(&str) -> Option<OsString>) -> Result<Option<PathBuf>, Error> {
    for key in ["LOCALAPPDATA", "USERPROFILE"] {
        let Some(value) = get(key).filter(|value| !value.is_empty()) else {
            continue;
        };
        let mut root = PathBuf::from(value);
        if !root.is_absolute() {
            return Err(Error::config(format!(
                "{key}: default host directory must be absolute"
            )));
        }
        if key == "USERPROFILE" {
            root = root.join("AppData").join("Local");
        }
        return Ok(Some(root.join("bagua").join("runtime").join("host.sock")));
    }
    Ok(None)
}

#[cfg(not(windows))]
pub(super) fn shell(environment: &BTreeMap<String, String>) -> (String, Vec<String>) {
    let executable = environment
        .get("SHELL")
        .filter(|path| PathBuf::from(path).is_absolute() && !path.contains('\0'))
        .cloned()
        .unwrap_or_else(|| "/bin/sh".into());
    (executable, vec!["-i".into()])
}

#[cfg(windows)]
pub(super) fn shell(environment: &BTreeMap<String, String>) -> (String, Vec<String>) {
    let executable = lookup(environment).unwrap_or_else(|| fallback(environment));
    (executable, vec!["-NoLogo".into()])
}

#[cfg(windows)]
fn lookup(values: &BTreeMap<String, String>) -> Option<String> {
    let paths = values
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))
        .map(|(_, value)| value)?;
    for entry in paths.split(';') {
        let trimmed = entry.trim().trim_matches('"');
        if trimmed.is_empty() {
            continue;
        }
        let candidate = PathBuf::from(trimmed).join("pwsh.exe");
        if candidate.is_file() {
            let resolved = std::path::absolute(&candidate).unwrap_or(candidate);
            if let Ok(text) = strip(resolved).into_os_string().into_string() {
                return Some(text);
            }
        }
    }
    None
}

#[cfg(windows)]
fn fallback(values: &BTreeMap<String, String>) -> String {
    let root = values
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("SYSTEMROOT"))
        .or_else(|| {
            values
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("WINDIR"))
        })
        .map(|(_, value)| value.as_str())
        .unwrap_or(r"C:\Windows");
    PathBuf::from(root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
        .to_string_lossy()
        .into_owned()
}

pub(super) fn strip(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(text) = path.to_str()
            && let Some(rest) = text.strip_prefix(r"\\?\")
            && !rest.starts_with(r"UNC\")
            && rest.as_bytes().get(1) == Some(&b':')
        {
            return PathBuf::from(rest);
        }
    }
    path
}

impl Loaded {
    pub fn apply(&self, args: &mut Options) {
        self.socket(args);
        super::launch::apply(args, &self.config.program);
    }

    pub fn locus(&self) -> Option<&serde_json::Value> {
        self.config.locus.as_ref()
    }

    pub fn clipboard(&self) -> client::Clipboard {
        client::Clipboard::new(&self.config.clipboard.target, self.config.clipboard.limit).unwrap()
    }

    pub(crate) fn browser(&self) -> bool {
        self.browser
    }

    pub(super) fn desktop(&mut self, get: &dyn Fn(&str) -> Option<OsString>) {
        let present = |name| get(name).is_some_and(|value| !value.is_empty());
        let isolated = ["SSH_CLIENT", "SSH_CONNECTION", "SSH_TTY", "CI"]
            .into_iter()
            .any(present);
        self.browser = !isolated
            && (cfg!(target_os = "windows")
                || ["DISPLAY", "WAYLAND_DISPLAY"].into_iter().any(present));
    }

    pub(super) fn socket(&self, args: &mut Options) {
        if args.socket.is_some() || matches!(args.selected(), Action::Capabilities) {
            return;
        }
        if self.explicit && self.config.host.socket.is_some() {
            args.socket = self.config.host.socket.clone();
            return;
        }
        args.socket = self
            .environment
            .clone()
            .or_else(|| self.config.host.socket.clone())
            .or_else(|| self.runtime.clone());
    }

    pub fn runtime(&self) -> Option<&std::path::Path> {
        self.runtime.as_deref()
    }
}
