use crate::{
    error::Error,
    options::{Action, Options},
};
use protocol::Failure;

pub(crate) fn execute(args: &Options, config: crate::config::Loaded) -> Result<(), Error> {
    let command = if matches!(
        args.selected(),
        Action::Open { .. }
            | Action::Connect { .. }
            | Action::Enter { .. }
            | Action::Serve { .. }
            | Action::Upgrade { .. }
            | Action::Control
    ) {
        None
    } else {
        Some(crate::command::parse(args.selected())?)
    };
    if args.request == 0 {
        return Err(Failure::Identity.into());
    }
    let attached = args.control.is_some() || args.session.is_some() || args.manage.is_some();
    if matches!(args.selected(), Action::Control) && attached {
        return Err(Failure::Payload.into());
    }
    let path = args.socket.as_deref().ok_or(Failure::Unavailable)?;
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    ))]
    {
        if matches!(
            args.selected(),
            Action::Open { .. } | Action::Connect { .. } | Action::Enter { .. }
        ) {
            return crate::tui::run(path, args, config);
        }
        if let Action::Upgrade { restart, resume } = args.selected() {
            let options = crate::startup::upgrade::Options {
                restart: *restart,
                resume: *resume,
            };
            return crate::startup::upgrade::run(path, args, &config, options);
        }
        if let Action::Serve { orphan } = args.selected() {
            let path = crate::startup::location(path, config.runtime().is_some(), true)?;
            let invocation = config.invocation.as_ref().ok_or(Failure::Unavailable)?;
            return crate::serve::run(&path, &config, invocation, *orphan);
        }
        let resolved = crate::startup::location(path, config.runtime().is_some(), false)?;
        let mut remote = crate::session::Session::connect(&resolved, args)?;
        let Some(command) = command else {
            return remote.control();
        };
        if let Some(session) = args.manage {
            remote.manage(session, args.lease)?;
        } else if let Some(session) = args.control.or(args.session) {
            remote.join(session, args.control.is_some())?;
        }
        let watch = matches!(command, protocol::Command::Subscribe { .. });
        if matches!(args.selected(), Action::Inspect { text: true, .. }) {
            remote.plain(command)?;
        } else {
            remote.call(command, true)?;
        }
        if watch {
            remote.watch()?;
        }
        Ok(())
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    )))]
    {
        let _ = (path, command);
        Err(Failure::Unavailable.into())
    }
}

pub(crate) fn capabilities(profile: protocol::Profile, request: u64, json: bool) {
    let up = protocol::wire::Upgrade::native();
    let tier = |ok: bool| if ok { "available" } else { "absent" };
    if json {
        let components = profile
            .components
            .iter()
            .map(|c| serde_json::json!({"name": c.component.name(), "state": c.state.name()}))
            .collect::<Vec<_>>();
        println!(
            "{}",
            serde_json::json!({
                "version": protocol::VERSION,
                "request": request,
                "runtime": profile.runtime,
                "components": components,
                "upgrade": {
                    "drain_restart": tier(up.restart),
                    "live_handoff": tier(up.handoff),
                    "manifest": tier(up.manifest),
                },
                "excluded": bagua::EXCLUDED,
            })
        );
        return;
    }
    println!("Terminal hosting available: {}", profile.runtime);
    for c in profile.components {
        println!("{}: {}", c.component.name(), c.state.name());
    }
    println!("upgrade.drain_restart: {}", tier(up.restart));
    println!("upgrade.live_handoff: {}", tier(up.handoff));
    println!("upgrade.manifest: {}", tier(up.manifest));
}
