use super::{Greeting, Output, Session};
use crate::{error::Error, options::Options};
use bagua::ipc::Connection;
use protocol::{
    Command, Request,
    wire::{Policy, Upgrade, Witness},
};
use std::time::Duration;

const VERSION: u16 = 10;
const SCHEMA: u64 = 0x6261_6775_615f_000a;

impl Greeting {
    pub(super) fn migratable(&self) -> bool {
        matches!(
            self,
            Self {
                version: VERSION,
                instance: Some(_),
                upgrade: Upgrade {
                    restart: true,
                    handoff: true,
                    manifest: true,
                },
                witness: Some(Witness {
                    schema: SCHEMA,
                    min: VERSION,
                    ..
                }),
                ..
            }
        )
    }
}

impl Session {
    pub(crate) fn drain(
        connection: Connection,
        args: &Options,
        restart: bool,
    ) -> Result<(Option<[u8; 16]>, bool), Error> {
        connection.bounded(Duration::from_secs(2))?;
        let (mut session, version) = Self::receive(connection, args, true)?;
        session.bounded(Duration::from_secs(10))?;
        let handoff = session.upgrade.handoff;
        if !restart && !handoff {
            return Err(Error::endpoint(
                "live handoff is not available on this platform; rerun with --restart",
            ));
        }
        let mut request = Request::identified(
            session.next,
            Command::Drain {
                manifest: Some(Policy::Retain),
            },
        )?;
        request.version = version;
        session.exchange(request, Output::Silent)?;
        Ok((session.instance, handoff))
    }
}

#[cfg(test)]
mod checks {
    use super::*;

    #[test]
    fn witness() {
        let mut greeting = Greeting {
            version: VERSION,
            actor: workspace::Id::new(1).unwrap(),
            canvas: workspace::Geometry::new(80, 24).unwrap(),
            identity: None,
            instance: Some([1; 16]),
            witness: Some(Witness {
                schema: SCHEMA,
                min: VERSION,
                release: "fixture".into(),
            }),
            upgrade: Upgrade {
                restart: true,
                handoff: true,
                manifest: true,
            },
        };
        assert!(greeting.migratable());
        greeting.upgrade.handoff = false;
        assert!(!greeting.migratable());
        greeting.upgrade.handoff = true;
        greeting.upgrade.manifest = false;
        assert!(!greeting.migratable());
        greeting.upgrade.manifest = true;
        greeting.instance = None;
        assert!(!greeting.migratable());
        greeting.instance = Some([1; 16]);
        greeting.witness.as_mut().unwrap().schema = protocol::wire::SCHEMA;
        assert!(!greeting.migratable());
    }
}
