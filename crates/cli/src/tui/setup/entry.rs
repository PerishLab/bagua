use super::{
    Action, Command, Display, Error, Failure, Geometry, Operation, Session, Target, choice,
};
use protocol::wire::Program;
use workspace::{Id, Sizing, Snapshot, State};

pub(super) struct Entry<'a, 'b> {
    pub rpc: &'a mut Session,
    pub options: &'a crate::options::Options,
    pub display: &'a mut Display<'b>,
    pub config: &'a crate::config::Loaded,
}

struct Joined {
    session: Id,
    control: bool,
}

impl Entry<'_, '_> {
    pub fn prepare(&mut self, viewport: Geometry) -> Result<Option<(Id, Option<Program>)>, Error> {
        let Action::Enter {
            name,
            existing,
            fixed,
            launch,
        } = self.options.selected()
        else {
            return Err(Failure::Payload.into());
        };
        let name = name
            .as_ref()
            .unwrap_or(&self.config.workspace().name)
            .clone();
        let program = crate::config::launch(launch)?;
        let entered = if !self.options.observe && !*fixed {
            let snapshot = self
                .rpc
                .call(Command::Workspace(Operation::Read), false)?
                .ok_or(Failure::Payload)?;
            preserve(&snapshot, &name, viewport)
        } else {
            viewport
        };
        let result = self.rpc.call(
            Command::Workspace(Operation::Enter(workspace::Entry {
                name: name.clone(),
                viewport: entered,
                create: !existing && !self.options.observe,
                observe: self.options.observe,
                fixed: *fixed,
            })),
            false,
        );
        match result {
            Ok(_) => {}
            Err(error) if error.refused(Failure::Workspace(workspace::Failure::Busy)) => {
                let Some(session) = self.occupied(&name, viewport, *fixed)? else {
                    return Ok(None);
                };
                if session.control {
                    start(self.rpc, session.session, program.as_ref(), None)?;
                }
                return Ok(Some((session.session, program)));
            }
            Err(error) => return Err(error),
        }
        let session = self.rpc.entered.take().ok_or(Failure::Payload)?;
        if !self.options.observe {
            let cwd = self
                .rpc
                .created
                .contains(&Target::Session(session))
                .then(|| launch.cwd.clone())
                .flatten();
            start(self.rpc, session, program.as_ref(), cwd)?;
        }
        Ok(Some((session, program)))
    }

    fn occupied(
        &mut self,
        name: &str,
        viewport: Geometry,
        fixed: bool,
    ) -> Result<Option<Joined>, Error> {
        let snapshot = self
            .rpc
            .call(Command::Workspace(Operation::Read), false)?
            .ok_or(Failure::Payload)?;
        let current = snapshot
            .sessions()
            .find(|session| session.name() == name)
            .ok_or(Failure::Target)?;
        let session = current.id();
        let expected = current.controller();
        let take = if let Some(owner) = expected.filter(|_| !self.options.take) {
            let size = current.viewport(owner).ok_or(Failure::Payload)?;
            let mut app = client::App::new(
                self.rpc.actor,
                session,
                terminal::Extent::new(viewport.columns(), viewport.rows()).unwrap(),
            );
            app.drift(self.rpc.drift);
            app.isolated(self.rpc.isolated);
            app.qualified(self.rpc.qualified);
            app.catalog(snapshot.clone())?;
            app.decorate(self.config.decor().clone());
            let caption = format!(
                "[t] Take [o] Observe [q/Esc] Cancel | owner #{} {}x{}",
                owner.value(),
                size.columns(),
                size.rows()
            );
            match choice::choose(self.display, &mut app, &caption, self.config)? {
                choice::Choice::Take => true,
                choice::Choice::Observe => false,
                choice::Choice::Cancel => return Ok(None),
            }
        } else {
            true
        };
        let (columns, rows) = self.display.terminal.size()?;
        let viewport =
            super::super::extent(columns, rows, self.display.rows).ok_or(Failure::Payload)?;
        let viewport = Geometry::new(
            viewport.width().min(self.rpc.canvas.columns()),
            viewport.height().min(self.rpc.canvas.rows()),
        )
        .unwrap();
        let joined = if take && !fixed {
            preserve(&snapshot, name, viewport)
        } else {
            viewport
        };
        self.rpc.call(
            Command::Workspace(Operation::Join {
                session,
                viewport: joined,
            }),
            false,
        )?;
        if take {
            self.rpc
                .call(
                    Command::Workspace(Operation::Take {
                        session,
                        expected,
                        fixed: fixed.then_some(current.geometry()),
                    }),
                    false,
                )
                .map_err(Error::taking)?;
            Ok(Some(Joined {
                session,
                control: true,
            }))
        } else {
            Ok(Some(Joined {
                session,
                control: false,
            }))
        }
    }
}

fn start(
    rpc: &mut Session,
    session: Id,
    program: Option<&Program>,
    cwd: Option<String>,
) -> Result<(), Error> {
    let snapshot = rpc
        .call(Command::Workspace(Operation::Read), false)?
        .ok_or(Failure::Payload)?;
    let current = snapshot
        .sessions()
        .find(|current| current.id() == session)
        .ok_or(Failure::Target)?;
    let selected = current
        .windows()
        .find(|window| Some(window.id()) == current.selected());
    let pane = match selected {
        Some(window) => {
            let pane = window
                .panes()
                .find(|pane| pane.id() == window.focus())
                .ok_or(Failure::Target)?;
            if pane.state() != State::Pending {
                return Ok(());
            }
            pane.id()
        }
        None => {
            rpc.call(Command::Workspace(Operation::Window(session)), false)?;
            rpc.created
                .iter()
                .find_map(|target| match target {
                    Target::Pane(pane) => Some(*pane),
                    _ => None,
                })
                .ok_or(Failure::Payload)?
        }
    };
    let command = match program {
        Some(program) => Command::Start {
            pane,
            program: program.clone(),
        },
        None => Command::Shell { pane, cwd },
    };
    rpc.call(command, false)?;
    Ok(())
}

fn preserve(snapshot: &Snapshot, name: &str, viewport: Geometry) -> Geometry {
    let Some(session) = snapshot.sessions().find(|session| session.name() == name) else {
        return viewport;
    };
    if !matches!(session.sizing(), Sizing::Automatic(_))
        || session.geometry().columns() != viewport.columns()
        || session.geometry().rows() <= viewport.rows()
    {
        return viewport;
    }
    let Some(window) = session
        .windows()
        .find(|window| Some(window.id()) == session.selected())
    else {
        return viewport;
    };
    let mut canvas = session.canvas();
    canvas.geometry = viewport;
    if window
        .placements(canvas)
        .is_ok_and(|places| places.len() == 1)
        && session
            .windows()
            .all(|other| other.id() == window.id() || other.placements(canvas).is_ok())
    {
        session.geometry()
    } else {
        viewport
    }
}

#[cfg(test)]
mod checks {
    use super::*;
    use workspace::{Axis, World};

    #[test]
    fn preserves() {
        let actor = Id::new(100).unwrap();
        let mut world = World::default();
        let tall = Geometry::new(56, 47).unwrap();
        let short = Geometry::new(56, 28).unwrap();
        world
            .apply(
                actor,
                Operation::Enter(workspace::Entry {
                    name: "workspace".into(),
                    viewport: tall,
                    create: true,
                    observe: false,
                    fixed: false,
                }),
            )
            .unwrap();
        let snapshot = world.snapshot();
        assert_eq!(preserve(&snapshot, "workspace", short), tall);
        assert_eq!(preserve(&snapshot, "other", short), short);
        assert_eq!(
            preserve(&snapshot, "workspace", Geometry::new(60, 28).unwrap()),
            Geometry::new(60, 28).unwrap()
        );
        assert_eq!(
            preserve(&snapshot, "workspace", Geometry::new(56, 50).unwrap()),
            Geometry::new(56, 50).unwrap()
        );
        world
            .apply(
                actor,
                Operation::Split {
                    pane: Id::new(3).unwrap(),
                    split: workspace::Split {
                        axis: Axis::Rows,
                        ratio: workspace::Ratio::default(),
                    },
                },
            )
            .unwrap();
        assert_eq!(preserve(&world.snapshot(), "workspace", short), short);
    }
}
