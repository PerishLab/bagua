use super::Loaded;
use crate::options::Options;

impl Loaded {
    pub fn host(&self) -> &bagua::config::Host {
        &self.config.host
    }

    pub fn report(&self, args: &Options) -> serde_json::Value {
        let mut host = serde_json::json!({"socket": args.socket.as_ref().or(self.runtime.as_ref()), "default": self.runtime.is_some()});
        if !self.host().providers.is_empty() {
            host["providers"] = serde_json::json!(self.host().providers.keys().collect::<Vec<_>>());
        }
        serde_json::json!({
            "version": self.config.version,
            "source": self.path,
            "explicit": self.explicit,
            "loaded": self.present,
            "client": {"prefix": self.prefix(), "escape_ms": self.config.client.escape},
            "host": host,
            "history": {"lines": self.config.history.lines, "bytes": self.config.history.bytes, "total": self.config.history.total},
            "workspace": {"name": self.config.workspace.name, "cwd": self.config.workspace.cwd},
            "program": self.config.program.as_ref().map(|program| serde_json::json!({
                "executable": program.executable, "cwd": program.cwd,
                "args": program.arguments.len(), "environment": program.environment.keys().collect::<Vec<_>>()
            })),
            "shell": self.config.shell.as_ref().map(|shell| serde_json::json!({
                "executable": shell.executable, "cwd": shell.cwd, "args": shell.arguments.len()
            })),
            "interactive_defaults": if self.config.program.is_none() { Some(defaults()) } else { None },
            "bindings": {"prefix": self.config.bindings.prefix, "direct": self.config.bindings.direct},
            "mouse": {"enabled": self.config.mouse.enabled, "resize": self.config.mouse.resize, "drag_select": self.config.mouse.drag, "copy_on_release": self.config.mouse.release, "modifier": self.config.mouse.modifier},
            "clipboard": {"target": self.config.clipboard.target, "limit": self.config.clipboard.limit},
            "header": {"enabled": self.config.header.enabled, "position":self.config.header.position, "mode":if self.decor.header.template.is_some() {"template"} else {"components"}, "format":self.decor.header.template.as_ref().map(|t|t.source()), "components":self.config.header.components, "border":self.decor.header.border, "color":self.decor.header.color, "active":self.decor.header.active, "inactive":self.decor.header.inactive, "foreground":self.decor.header.foreground, "highlight":self.decor.header.highlight},
            "status": {"position":self.config.status.position, "mode":if self.decor.status.layout.is_some() {"template"} else {"components"}, "rows":self.decor.status.rows(), "lines":self.decor.status.layout.as_ref().map(|layout|layout.lines.iter().map(|line|serde_json::json!({"left":line.left.source(),"center":line.center.source(),"right":line.right.source(),"fill":line.fill})).collect::<Vec<_>>()), "components":self.config.status.components, "color":self.decor.status.color, "active":self.decor.status.active, "inactive":self.decor.status.inactive, "foreground":self.decor.status.foreground, "highlight":self.decor.status.highlight, "separator":self.decor.status.separator, "timezone":self.config.status.timezone, "refresh_seconds":self.config.status.refresh},
            "reload": ["client.prefix", "client.escape_ms", "bindings", "mouse", "clipboard", "header", "status"],
            "restart": ["host.socket", "host.providers", "shell", "program", "history", "workspace", "locus"],
            "locus": {"configured": self.locus().is_some(), "default": "off", "buffer": buffer(), "failure": "diagnostic only; business result is preserved"},
            "unsupported": [],
        })
    }
}

fn defaults() -> &'static str {
    if cfg!(windows) {
        "Host uses [shell], or pwsh.exe on its PATH or Windows PowerShell, with a sanitized Host environment. Enter sets the new session origin."
    } else {
        "Host uses [shell], or its SHELL or /bin/sh, with a sanitized Host environment. Enter sets the new session origin."
    }
}

fn buffer() -> &'static str {
    if cfg!(windows) {
        "private persistent LOCALAPPDATA/bagua/state/locus"
    } else {
        "private persistent state/bagua/locus"
    }
}
