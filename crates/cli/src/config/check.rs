use crate::error::Error;
use std::time::Duration;

pub(super) fn decor(config: &bagua::config::Config) -> Result<client::Decor, Error> {
    super::decor::decor(config)
}

pub(super) fn check(config: &bagua::config::Config) -> Result<(client::Keys, Duration), Error> {
    if config.version != 1 {
        return Err(Error::config("version: expected configuration version 1"));
    }
    client::Clipboard::new(&config.clipboard.target, config.clipboard.limit).map_err(|_| {
        Error::config("clipboard: target must be local or osc52; limit must be 1..=1048576 bytes")
    })?;
    client::Mouse::modifier(&config.mouse.modifier)
        .map_err(|_| Error::config("mouse.modifier: expected alt or shift"))?;
    config.history.check().map_err(|_| {
        Error::config(
            "history: lines must be 0..=50000, bytes <=67108864 and bytes <= total <=268435456",
        )
    })?;
    if !workspace::valid(&config.workspace.name) {
        return Err(Error::config(
            "workspace.name: expected 1..=64 UTF-8 bytes without controls or surrounding whitespace",
        ));
    }
    if !matches!(config.workspace.cwd.as_str(), "foreground" | "launch") {
        return Err(Error::config(
            "workspace.cwd: expected foreground or launch",
        ));
    }
    if config.client.escape > 1000 {
        return Err(Error::config("client.escape_ms: expected 0..=1000"));
    }
    let prefix = config.client.prefix.strip_prefix("C-").unwrap_or("");
    let mut chars = prefix.chars();
    let key = chars
        .next()
        .ok_or_else(|| Error::config("client.prefix: expected C-<letter>"))?;
    if chars.next().is_some() {
        return Err(Error::config("client.prefix: expected one control letter"));
    }
    let keys = client::Keys::new(key).map_err(|_| {
        Error::config(
            "client.prefix: use C-a..C-z except C-h/C-i/C-j/C-m, which decode as navigation keys",
        )
    })?.bind(&config.bindings.prefix, &config.bindings.direct).map_err(|_| {
        Error::config("bindings: invalid key/action, duplicate key, reserved prefix or more than 128 entries")
    })?;
    if config
        .host
        .socket
        .as_ref()
        .is_some_and(|path| !path.is_absolute())
    {
        return Err(Error::config("host.socket: expected an absolute path"));
    }
    if !config.host.valid() {
        return Err(Error::config(
            "host.providers: expected bounded named Linux providers with absolute executables and fixed arguments",
        ));
    }
    if let Some(shell) = &config.shell {
        super::launch::shell(shell)?;
    }
    if let Some(program) = &config.program {
        super::launch::check(program)?;
    }
    Ok((keys, Duration::from_millis(config.client.escape)))
}
