mod queue;
mod reconnect;
mod runner;
mod setup;

use crate::{error::Error, options::Options};
use std::path::Path;

#[locus::trace(with = crate::observation::view())]
pub(crate) fn run(path: &Path, args: &Options, config: crate::config::Loaded) -> Result<(), Error> {
    if args.request == 0 {
        return Err(protocol::Failure::Identity.into());
    }
    if args.json || args.control.is_some() || args.session.is_some() {
        return Err(protocol::Failure::Payload.into());
    }
    let (signals, stop) = crate::serve::listen()?;
    let notes = config.notes.clone();
    notes.safe(false);
    let mut terminal = client::Terminal::enter()?;
    let connection = if matches!(args.selected(), crate::options::Action::Enter { .. }) {
        crate::startup::connect(path, args, &config)
    } else {
        crate::startup::location(path, config.runtime().is_some(), false)
            .and_then(|resolved| crate::session::Session::connect(&resolved, args))
            .map(|mut session| {
                if config
                    .invocation
                    .as_ref()
                    .is_some_and(|invocation| session.identity != Some(invocation.image))
                {
                    session.drift = true;
                }
                session
            })
    };
    let mut successor = None;
    let result = connection
        .and_then(|rpc| {
            setup::prepare(
                rpc,
                args,
                &mut setup::Display {
                    terminal: &mut terminal,
                    stop: &stop,
                    rows: config.decor().status.rows(),
                },
                &config,
            )
        })
        .and_then(|runner| match runner {
            Some(runner) => {
                let endpoint = crate::startup::location(path, config.runtime().is_some(), false)
                    .unwrap_or_else(|_| path.to_path_buf());
                let mut runner = runner.configure(config).endpoint(endpoint);
                runner.run(&mut terminal, &stop, &signals)?;
                successor = runner.successor.take();
                Ok(())
            }
            None => Ok(()),
        });
    let restored = terminal.finish();
    notes.safe(restored.is_ok());
    crate::observation::event::terminal(restored.is_ok());
    match (result, restored) {
        (Err(error), Err(cleanup)) => {
            eprintln!("bagua terminal restoration failed: {cleanup}");
            Err(error)
        }
        (Err(error), _) => Err(error),
        (_, Err(error)) => Err(error.into()),
        _ => {
            drop(terminal);
            drop(signals);
            reconnect::launch(successor)
        }
    }
}

pub(super) fn extent(columns: u16, rows: u16, reserved: u16) -> Option<terminal::Extent> {
    if columns < 2 || rows <= reserved {
        return None;
    }
    terminal::Extent::new(columns.min(512), (rows - reserved).min(256 - reserved))
}
