mod view;
use protocol::wire::Program;
use radicula_config::Cascade;
use serde::Deserialize;
use std::path::PathBuf;
pub use view::{Header, Line, Status};

#[derive(Clone, Debug, PartialEq, Cascade)]
#[cascade(strict)]
pub struct Config {
    pub version: u16,
    #[cascade(section)]
    pub client: Client,
    #[cascade(section)]
    pub host: Host,
    #[cascade(section)]
    pub history: History,
    #[cascade(section)]
    pub workspace: Workspace,
    #[cascade(section)]
    pub bindings: Bindings,
    #[cascade(section)]
    pub mouse: Mouse,
    #[cascade(section)]
    pub clipboard: Clipboard,
    #[cascade(section)]
    pub header: Header,
    #[cascade(section)]
    pub status: Status,
    pub program: Option<Program>,
    pub shell: Option<Shell>,
    pub locus: Option<serde_json::Value>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            client: Client::default(),
            host: Host::default(),
            history: History::default(),
            workspace: Workspace::default(),
            bindings: Bindings::default(),
            mouse: Mouse::default(),
            clipboard: Clipboard::default(),
            header: Header::default(),
            status: Status::default(),
            program: None,
            shell: None,
            locus: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shell {
    pub executable: String,
    #[serde(default, rename = "args")]
    pub arguments: Vec<String>,
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Cascade)]
#[cascade(section, strict)]
#[serde(default, deny_unknown_fields)]
pub struct Mouse {
    pub enabled: bool,
    pub resize: bool,
    #[serde(rename = "drag_select")]
    #[cascade(name = "drag_select")]
    pub drag: bool,
    #[serde(rename = "copy_on_release")]
    #[cascade(name = "copy_on_release")]
    pub release: bool,
    pub modifier: String,
}

impl Default for Mouse {
    fn default() -> Self {
        Self {
            enabled: true,
            resize: true,
            drag: true,
            release: true,
            modifier: if cfg!(windows) { "alt" } else { "shift" }.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Cascade)]
#[cascade(section, strict)]
#[serde(default, deny_unknown_fields)]
pub struct Clipboard {
    pub target: String,
    pub limit: usize,
}

impl Default for Clipboard {
    fn default() -> Self {
        Self {
            target: "local".into(),
            limit: 262_144,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Cascade)]
#[cascade(section, strict)]
#[serde(default, deny_unknown_fields)]
pub struct Bindings {
    pub prefix: std::collections::BTreeMap<String, String>,
    pub direct: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Cascade)]
#[cascade(section, strict)]
#[serde(default, deny_unknown_fields)]
pub struct Client {
    pub prefix: String,
    #[serde(rename = "escape_ms")]
    #[cascade(name = "escape_ms")]
    pub escape: u64,
}

impl Default for Client {
    fn default() -> Self {
        Self {
            prefix: "C-g".into(),
            escape: 50,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Cascade)]
#[cascade(section, strict)]
#[serde(default, deny_unknown_fields)]
pub struct Host {
    pub socket: Option<PathBuf>,
    pub providers: std::collections::BTreeMap<String, Provider>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub executable: PathBuf,
    #[serde(default, rename = "args")]
    pub arguments: Vec<String>,
}

impl Host {
    pub fn valid(&self) -> bool {
        if self.providers.is_empty() {
            return true;
        }
        cfg!(all(target_os = "linux", target_arch = "x86_64"))
            && self.providers.len() <= 16
            && self
                .providers
                .iter()
                .all(|(name, provider)| provider.valid(name))
    }
}

impl Provider {
    fn valid(&self, name: &str) -> bool {
        let named = (1..=64).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
        let bounded = self.arguments.len() <= 32
            && self
                .arguments
                .iter()
                .all(|arg| arg.len() <= 4096 && !arg.contains('\0'));
        named && bounded && self.executable.is_absolute()
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Cascade)]
#[cascade(section, strict)]
#[serde(default, deny_unknown_fields)]
pub struct Workspace {
    pub name: String,
    pub cwd: String,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            name: "workspace".into(),
            cwd: if cfg!(windows) {
                "launch"
            } else {
                "foreground"
            }
            .into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Cascade)]
#[cascade(section, strict)]
#[serde(default, deny_unknown_fields)]
pub struct History {
    pub lines: usize,
    pub bytes: usize,
    pub total: usize,
}

impl Default for History {
    fn default() -> Self {
        Self {
            lines: terminal::HISTORY,
            bytes: terminal::STORAGE,
            total: 256 * 1024 * 1024,
        }
    }
}

impl History {
    pub fn check(self) -> Result<(), protocol::Failure> {
        terminal::History::new(self.lines, self.bytes).map_err(|_| protocol::Failure::Capacity)?;
        if self.total > 256 * 1024 * 1024 || self.total < self.bytes {
            return Err(protocol::Failure::Capacity);
        }
        Ok(())
    }
}
