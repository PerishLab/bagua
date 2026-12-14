mod launch;
pub(crate) use launch::Launch;
mod mount;
use clap::{Args as Group, Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(name = "bagua", version = plumb::version!("BAGUA"))]
#[command(
    about = "A persistent terminal workspace with native local machine control and interactive clients."
)]
pub(crate) struct Options {
    #[arg(long, global = true, help = "Read explicit bagua.toml")]
    pub config: Option<std::path::PathBuf>,
    #[arg(long = "no-config", global = true, conflicts_with = "config")]
    pub bare: bool,
    #[arg(long, global = true, help = "Emit structured JSON output")]
    pub json: bool,
    #[arg(long, global = true, help = "Explicit absolute host socket path")]
    pub socket: Option<std::path::PathBuf>,
    #[arg(long, global = true, help = "Join and acquire this session")]
    pub control: Option<u64>,
    #[arg(long, id = "observer", global = true, conflicts_with = "control")]
    pub session: Option<u64>,
    #[arg(long, global = true, default_value_t = 1)]
    pub request: u64,
    #[arg(long, global = true, conflicts_with_all = ["observe", "control", "observer"])]
    pub take: bool,
    #[arg(long, global = true, conflicts_with_all = ["take", "control", "observer"])]
    pub observe: bool,
    #[arg(
        long,
        global = true,
        conflicts_with_all = ["control", "observer", "take", "observe"],
        help = "Join as an external manager for non-focused resources"
    )]
    pub manage: Option<u64>,
    #[arg(
        long,
        global = true,
        requires = "manage",
        help = "Present an active pane lease fencing generation"
    )]
    pub lease: Option<u64>,
    #[arg(long = "allow-host-drift", global = true, conflicts_with = "strict")]
    pub drift: bool,
    #[arg(long = "strict-image", global = true)]
    pub strict: bool,
    #[command(subcommand)]
    pub action: Option<Action>,
}

#[derive(Group)]
pub(crate) struct Dimensions {
    #[arg(long, default_value_t = 80)]
    pub columns: u16,
    #[arg(long, default_value_t = 24)]
    pub rows: u16,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Axis {
    Columns,
    Rows,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Kind {
    Session,
    Window,
    Pane,
}

#[derive(Subcommand)]
pub(crate) enum Action {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[command(about = "Run one local Codex frontend and offer its snapshots for this pane")]
    Codex { generation: u64 },
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[command(hide = true)]
    Statusline {
        mailbox: std::path::PathBuf,
        actor: u64,
    },
    #[command(about = "Inspect, select or read a pane mount on this host instance")]
    Mount(mount::Mount),
    #[command(
        about = "Enter an exact named workspace, creating it if absent and requesting control"
    )]
    Enter {
        name: Option<String>,
        #[arg(long, help = "Require an existing named workspace")]
        existing: bool,
        #[arg(
            long,
            conflicts_with = "observe",
            help = "Acquire while preserving the current canvas"
        )]
        fixed: bool,
        #[command(flatten)]
        launch: Launch,
    },
    #[command(about = "Validate and show active configuration, sources and reload policy")]
    Config,
    #[command(about = "Open a session, explicitly launch a program and enter interactive control")]
    Open {
        #[command(flatten)]
        launch: Launch,
    },
    #[command(about = "Connect an interactive observer; --take explicitly acquires control")]
    Connect {
        session: u64,
        #[arg(long, hide = true, conflicts_with_all = ["take", "observe"])]
        continuation: Option<String>,
        #[arg(long, requires = "take")]
        fixed: bool,
        #[command(flatten)]
        launch: Launch,
    },
    #[command(about = "Run the persistent host in the foreground")]
    Serve {
        #[arg(long, hide = true)]
        orphan: bool,
    },
    #[command(hide = true)]
    Keeper {
        #[arg(long)]
        socket: std::path::PathBuf,
        #[arg(long)]
        pane: u64,
        #[arg(long)]
        stamp: String,
    },
    #[command(about = "Exchange JSON requests and messages over one persistent connection")]
    Control,
    #[command(about = "Gracefully stop this host and reclaim its owned processes")]
    Shutdown,
    #[command(about = "Read a complete terminal snapshot from a joined session")]
    Inspect {
        pane: u64,
        #[arg(
            long,
            conflicts_with = "json",
            help = "Render a readable plain-text summary and screen snapshot"
        )]
        text: bool,
    },
    #[command(about = "Start an explicit program in a pending pane")]
    Start {
        pane: u64,
        #[arg(long)]
        executable: String,
        #[arg(long)]
        cwd: String,
        #[arg(long = "arg", allow_hyphen_values = true)]
        arguments: Vec<String>,
        #[arg(long = "env")]
        environment: Vec<String>,
    },
    #[command(about = "Submit one explicit terminal key")]
    Key {
        pane: u64,
        #[arg(value_enum)]
        key: Key,
    },
    #[command(about = "Inspect the exact implemented capability scope")]
    Capabilities,
    #[command(about = "Subscribe to one exact target")]
    Watch {
        #[arg(value_enum)]
        kind: Kind,
        id: u64,
    },
    #[command(about = "Cancel one subscription")]
    Unwatch {
        #[arg(value_enum)]
        kind: Kind,
        id: u64,
    },
    #[command(about = "Create a session")]
    New {
        #[command(flatten)]
        size: Dimensions,
        #[arg(long)]
        name: Option<String>,
    },
    #[command(about = "List sessions")]
    List,
    #[command(about = "Join as an observer")]
    Attach {
        session: u64,
        #[command(flatten)]
        size: Dimensions,
    },
    #[command(about = "Acquire control, optionally with explicit fixed geometry")]
    Acquire {
        session: u64,
        #[arg(long, requires_all = ["columns", "rows"])]
        fixed: bool,
        #[arg(long, requires = "fixed")]
        columns: Option<u16>,
        #[arg(long, requires = "fixed")]
        rows: Option<u16>,
    },
    #[command(about = "Transfer control to a connected client")]
    Transfer { session: u64, client: u64 },
    #[command(about = "Leave a session")]
    Detach { session: u64 },
    #[command(about = "Add a window")]
    Window { session: u64 },
    #[command(about = "Split a pane")]
    Split {
        pane: u64,
        #[arg(long, value_enum)]
        axis: Axis,
        #[arg(long, default_value_t = 500)]
        ratio: u16,
    },
    #[command(about = "Select a pane and its window")]
    Focus { pane: u64 },
    #[command(about = "Acquire an exclusive lease on a pane")]
    Lock {
        pane: u64,
        #[arg(
            long,
            help = "Lease duration in seconds (1..=3600); omitted binds to connection"
        )]
        ttl: Option<u64>,
    },
    #[command(about = "Release an exclusive lease on a pane")]
    Unlock {
        pane: u64,
        #[arg(long, help = "Force-revoke another holder's lease (controller only)")]
        force: bool,
    },
    #[command(about = "Rename an exact session or window without changing its identity")]
    Rename {
        #[arg(value_enum)]
        kind: Kind,
        id: u64,
        name: String,
    },
    #[command(about = "Close one exact object")]
    Close {
        #[arg(value_enum)]
        kind: Kind,
        id: u64,
    },
    #[command(about = "Report this client's viewport")]
    Resize {
        session: u64,
        #[command(flatten)]
        size: Dimensions,
    },
    #[command(about = "Set automatic/fixed geometry policy")]
    Size {
        session: u64,
        #[arg(long)]
        fixed: bool,
        #[command(flatten)]
        size: Dimensions,
    },
    #[command(about = "Submit text or paste to a pane")]
    Send {
        pane: u64,
        text: String,
        #[arg(long)]
        paste: bool,
    },
    #[command(about = "Read host diagnostics")]
    Status,
    #[command(about = "Terminate unowned orphan keepers and remove stale keeper sockets")]
    Reap,
    #[command(about = "Upgrade or warmly restart the running host")]
    Upgrade {
        #[arg(
            long,
            help = "Drain and restart the host while preserving workspace layout"
        )]
        restart: bool,
        #[arg(
            long = "resume-auto",
            visible_alias = "resume",
            requires = "restart",
            help = "Automatically launch default shell in restored pending panes"
        )]
        resume: bool,
    },
}

static DEFAULT: Action = Action::ordinary();

impl Action {
    pub(crate) const fn ordinary() -> Self {
        Self::Enter {
            name: None,
            existing: false,
            fixed: false,
            launch: Launch {
                executable: None,
                cwd: None,
                arguments: Vec::new(),
                environment: Vec::new(),
            },
        }
    }
}

impl Options {
    pub fn selected(&self) -> &Action {
        self.action.as_ref().unwrap_or(&DEFAULT)
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Key {
    Enter,
    Tab,
    Escape,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}
