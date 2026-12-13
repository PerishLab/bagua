mod command;
mod config;
mod error;
#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
))]
#[path = "startup/observation/mod.rs"]
mod observation;
mod options;
mod remote;
#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
))]
mod serve;
#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
))]
mod session;
#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
))]
mod startup;
#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
))]
mod tui;

use clap::Parser;
use error::Error;
use options::Options;
use protocol::Request;
use std::process::ExitCode;

fn main() -> ExitCode {
    if let Err(error) = plumb::identity!("BAGUA") {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    let mut args = Options::parse();
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    ))]
    if let Some(result) = startup::local(&args, |key| std::env::var_os(key)) {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                report(error, args.json, args.request);
                ExitCode::from(2)
            }
        };
    }
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    ))]
    let mut observation = None;
    let result = config::load(&args, &|name| std::env::var_os(name)).and_then(|mut config| {
        config.apply(&mut args);
        entry(&mut args)?;
        config::validate(&args)?;
        #[cfg(any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "windows", target_arch = "x86_64")
        ))]
        initialize(&args, &mut config)?;
        #[cfg(any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "windows", target_arch = "x86_64")
        ))]
        {
            let active = observe(&args, &config);
            config.notes = active.notes.clone();
            observation = Some(active);
        }
        execute(&args, config)
    });
    let code = match result {
        Ok(()) => 0,
        Err(error) => {
            report(error, args.json, args.request);
            2
        }
    };
    #[cfg(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    ))]
    if let Some(observation) = observation {
        observation.finish(code, args.json);
    }
    ExitCode::from(code as u8)
}

#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
))]
fn observe(args: &Options, config: &config::Loaded) -> observation::Observer {
    let get = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let state = get("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| get("HOME").map(|home| std::path::PathBuf::from(home).join(".local/state")));
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    let state = get("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            get("USERPROFILE")
                .map(|home| std::path::PathBuf::from(home).join("AppData").join("Local"))
        });
    let command = match args.selected() {
        options::Action::Serve { .. } => "host",
        options::Action::Control => "control",
        options::Action::Config => "config",
        _ if args.socket.is_some() => "client",
        _ => "local",
    };
    observation::Observer::start(
        config,
        command,
        observation::Inputs {
            state,
            endpoint: std::env::var_os("LOCUS_API"),
            parent: std::env::var_os("LOCUS_PARENT"),
        },
    )
}

#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
))]
fn initialize(args: &Options, config: &mut config::Loaded) -> Result<(), Error> {
    if matches!(
        args.selected(),
        options::Action::Enter { .. }
            | options::Action::Connect { .. }
            | options::Action::Open { .. }
    ) {
        config.slot = slot();
    }
    if !matches!(
        args.selected(),
        options::Action::Enter { .. }
            | options::Action::Serve { .. }
            | options::Action::Upgrade { .. }
    ) {
        return Ok(());
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let executable = std::path::PathBuf::from("/proc/self/exe");
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    let executable = std::env::current_exe()?;
    let image = startup::image(&executable)?;
    let pairs = config::sanitize(std::env::vars_os());
    let shell = if matches!(args.selected(), options::Action::Serve { .. }) {
        let environment = pairs
            .iter()
            .filter_map(|(key, value)| Some((key.to_str()?.to_owned(), value.to_str()?.to_owned())))
            .collect();
        Some(config.shell(environment, cwd()?))
    } else {
        None
    };
    config.invocation = Some(startup::Invocation {
        executable,
        image,
        environment: radicula_process::Environment::new(pairs),
        shell,
    });
    Ok(())
}

fn entry(args: &mut Options) -> Result<(), Error> {
    if !args.observe
        && let options::Action::Enter { launch, .. } =
            args.action.get_or_insert_with(options::Action::ordinary)
        && launch.executable.is_none()
        && launch.cwd.is_none()
    {
        launch.cwd = Some(cwd()?);
    }
    Ok(())
}

fn cwd() -> Result<String, Error> {
    config::strip(std::env::current_dir()?)
        .into_os_string()
        .into_string()
        .map_err(|_| Error::config("interactive default cwd must be UTF-8"))
}

#[cfg_attr(
    any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    ),
    locus::trace(with = observation::view())
)]
fn execute(args: &Options, config: config::Loaded) -> Result<(), Error> {
    if matches!(args.selected(), options::Action::Config) {
        println!("{}", config.report(args));
        return Ok(());
    }
    if args.socket.is_some() || !matches!(args.selected(), options::Action::Capabilities) {
        return remote::execute(args, config);
    }
    let command = command::parse(args.selected())?;
    let profile = bagua::dispatch(Request::identified(args.request, command)?)?;
    remote::capabilities(profile, args.request, args.json);
    Ok(())
}

fn report(error: Error, json: bool, request: u64) {
    let request = error.correlation(request);
    if json {
        eprintln!(
            "{}",
            serde_json::json!({
                "error": error.code(),
                "request": request,
                "message": error.message(),
            })
        );
    } else {
        eprintln!("{}: {}", error.code(), error.message());
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "windows"),
    target_arch = "x86_64"
))]
fn slot() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let running = std::env::current_exe().ok()?;
    let identity = startup::image(&running).ok()?;
    let entry = std::env::args_os().next().map(PathBuf::from);
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let installed = home.map(|path| {
        PathBuf::from(path)
            .join(".local/bin")
            .join(if cfg!(windows) { "bagua.exe" } else { "bagua" })
    });
    [entry, installed, Some(running)]
        .into_iter()
        .flatten()
        .find(|path| path.is_absolute() && startup::image(path).ok() == Some(identity))
}
