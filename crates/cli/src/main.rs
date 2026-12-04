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

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const KEYS: &[&str] = &[
    "HOME",
    "PATH",
    "XDG_CONFIG_HOME",
    "XDG_RUNTIME_DIR",
    "XDG_STATE_HOME",
    "LOCUS_API",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
];

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const KEYS: &[&str] = &[
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "PATH",
    "PATHEXT",
    "LOCALAPPDATA",
    "APPDATA",
    "USERPROFILE",
    "TEMP",
    "TMP",
    "LOCUS_API",
    "TZ",
];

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
        defaults(&mut args, &config)?;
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
    let mut envmap = std::collections::BTreeMap::new();
    let pairs: Vec<_> = KEYS
        .iter()
        .copied()
        .filter_map(|key| {
            let value = std::env::var_os(key)?;
            if let Ok(text) = value.clone().into_string() {
                envmap.insert(key.to_owned(), text);
            }
            Some((key.into(), value))
        })
        .collect();
    let (sh, argv) = config::shell(&envmap);
    envmap.insert("TERM".into(), "xterm-256color".into());
    config.invocation = Some(startup::Invocation {
        executable,
        image,
        environment: radicula_process::Environment::new(pairs),
        shell: protocol::wire::Program {
            executable: sh,
            arguments: argv,
            cwd: String::new(),
            environment: envmap,
        },
    });
    Ok(())
}

fn defaults(args: &mut Options, config: &config::Loaded) -> Result<(), Error> {
    let want = matches!(args.selected(), options::Action::Enter { launch, .. } if launch.executable.is_none())
        || matches!(
            args.selected(),
            options::Action::Upgrade { resume: true, .. }
        );
    if args.observe || !want {
        return Ok(());
    }
    let mut environment = std::collections::BTreeMap::new();
    for (key, value) in std::env::vars_os() {
        let key = key
            .into_string()
            .map_err(|_| Error::config("interactive default environment key must be UTF-8"))?;
        if config::reserved(&key) {
            continue;
        }
        if cfg!(windows) && (key.is_empty() || key.contains('=')) {
            continue;
        }
        let value = value
            .into_string()
            .map_err(|_| Error::config("interactive default environment value must be UTF-8"))?;
        environment.insert(key, value);
    }
    let (executable, argv) = config::shell(&environment);
    if cfg!(windows) {
        environment.retain(|key, _| !key.eq_ignore_ascii_case("TERM"));
    }
    environment.insert("TERM".into(), "xterm-256color".into());
    let cwd = std::env::current_dir()?
        .into_os_string()
        .into_string()
        .map_err(|_| Error::config("interactive default cwd must be UTF-8"))?;
    config.defaults(
        args,
        protocol::wire::Program {
            executable,
            arguments: argv,
            cwd,
            environment,
        },
    )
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
