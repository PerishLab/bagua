use super::Host;
use protocol::{Failure, wire::Program};
use std::path::Path;
use workspace::Id;

pub(super) fn valid(cwd: &str) -> bool {
    cwd.len() <= 4096 && !cwd.contains('\0') && Path::new(cwd).is_absolute()
}

pub(super) fn reserved(key: &str) -> bool {
    const NAMES: [&str; 4] = [
        "BAGUA_SOCKET",
        "BAGUA_SESSION",
        "BAGUA_WINDOW",
        "BAGUA_PANE",
    ];
    NAMES.iter().any(|name| {
        if cfg!(windows) {
            key.eq_ignore_ascii_case(name)
        } else {
            key == *name
        }
    })
}

impl Host {
    pub(super) fn spawn(
        &self,
        program: &Program,
        size: pty::Size,
    ) -> Result<crate::keeper::Runner, protocol::wire::Fault> {
        let environment: Vec<_> = program
            .environment
            .iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        let mut launch = pty::Launch::new(
            program.executable.clone().into(),
            program.cwd.clone().into(),
            radicula_process::Environment::new(environment),
            size,
        );
        launch.arguments = program.arguments.iter().map(Into::into).collect();
        pty::Process::spawn(launch)
            .map(crate::keeper::Runner::Direct)
            .map_err(super::super::effects::fault)
    }
    pub(super) fn shell(
        &mut self,
        actor: Id,
        request: u64,
        data: (Id, Option<String>),
    ) -> Result<(), Failure> {
        let (pane, cwd) = data;
        let location = self.authorize(actor, pane)?;
        if cwd.as_deref().is_some_and(|cwd| !valid(cwd)) {
            return Err(Failure::Payload);
        }
        let mut program = self.shell.clone().ok_or(Failure::Unavailable)?;
        if let Some(cwd) = self.directory(location.0, pane, cwd.as_deref()) {
            program.cwd = cwd.into();
        }
        self.launch(actor, request, location, (pane, program))
    }

    fn directory<'a>(&'a self, session: Id, pane: Id, cwd: Option<&'a str>) -> Option<&'a str> {
        cwd.or_else(|| self.saved.get(&pane).map(String::as_str))
            .or_else(|| self.launch.then(|| self.world.origin(session)).flatten())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence() {
        let mut host = Host::new();
        let geometry = workspace::Geometry::new(80, 24).unwrap();
        let created = host.world.create(geometry).unwrap();
        let (session, pane) = (created.session, created.pane);
        host.world.anchor(session, "origin".into()).unwrap();

        assert_eq!(host.directory(session, pane, None), None);
        host.launch = true;
        assert_eq!(host.directory(session, pane, None), Some("origin"));
        host.saved.insert(pane, "saved".into());
        assert_eq!(host.directory(session, pane, None), Some("saved"));
        assert_eq!(
            host.directory(session, pane, Some("explicit")),
            Some("explicit")
        );
    }
}
