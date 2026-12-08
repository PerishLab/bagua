use super::Host;
use protocol::Failure;
use std::path::Path;
use workspace::Id;

pub(super) fn valid(cwd: &str) -> bool {
    cwd.len() <= 4096 && !cwd.contains('\0') && Path::new(cwd).is_absolute()
}

impl Host {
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
