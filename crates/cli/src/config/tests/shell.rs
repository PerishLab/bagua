use super::{Loaded, fs};

#[test]
fn envelope() {
    let markers = [
        "BAGUA_SOCKET",
        "BAGUA_OTHER",
        "LOCUS_PARENT",
        "SSH_CLIENT",
        "SSH_CONNECTION",
        "SSH_TTY",
        "WT_SESSION",
        "TERM_PROGRAM",
        "TERM_PROGRAM_VERSION",
        "WEZTERM_PANE",
        "KITTY_WINDOW_ID",
        "ALACRITTY_LOG",
        "VTE_VERSION",
        "TMUX",
        "TMUX_PANE",
        "STY",
        "",
        "=C:",
        "TERM",
        "NO_COLOR",
        "COLORTERM",
        "FORCE_COLOR",
        "CLICOLOR",
        "CLICOLOR_FORCE",
    ];
    let retained = [
        "CARGO_HOME",
        "RUSTUP_HOME",
        "GOPATH",
        "XDG_TOOL",
        "SSH_AUTH_SOCK",
        "PATH",
    ];
    #[cfg(windows)]
    let markers = markers.into_iter().chain([
        "ssh_connection",
        "no_color",
        "colorterm",
        "force_color",
        "clicolor",
        "clicolor_force",
    ]);
    let pairs = markers
        .into_iter()
        .chain(retained)
        .map(|key| (key.into(), "value".into()));
    let clean: std::collections::BTreeMap<_, _> =
        super::super::sanitize(pairs).into_iter().collect();
    assert_eq!(clean.len(), retained.len() + 1);
    for key in retained {
        assert_eq!(clean.get(std::ffi::OsStr::new(key)).unwrap(), "value");
    }
    assert_eq!(
        clean.get(std::ffi::OsStr::new("TERM")).unwrap(),
        "xterm-256color"
    );
}

#[test]
fn shell() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("bagua.toml");
    let executable = if cfg!(windows) {
        r"C:\Windows\System32\cmd.exe"
    } else {
        "/bin/sh"
    };
    let cwd = if cfg!(windows) { r"C:\host" } else { "/host" };
    fs::write(
        &path,
        format!("[shell]\nexecutable='{executable}'\nargs=['flag']\ncwd='{cwd}'\n"),
    )
    .unwrap();
    let config = Loaded::read(Some(path), true).unwrap();
    let environment = std::collections::BTreeMap::from([("TERM".into(), "xterm-256color".into())]);
    let program = config.shell(environment.clone(), "fallback".into());
    assert_eq!(program.executable, executable);
    assert_eq!(program.arguments, ["flag"]);
    assert_eq!(program.cwd, cwd);
    assert_eq!(program.environment, environment);
}
