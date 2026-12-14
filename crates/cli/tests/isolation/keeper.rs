use super::{EXE, eof, pipe};
use bagua::ipc::{Connection, Service};
use protocol::{
    Command, Request,
    wire::{Message, Program},
};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use workspace::{Geometry, Id, Operation, Target};

struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(super) fn check() {
    let directory = tempfile::tempdir().unwrap();
    bagua::ipc::secure(directory.path()).unwrap();
    let socket = directory.path().join("host.sock");
    let mut service = Service::bind(&socket).unwrap();
    service.keeper(EXE.into());
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| service.run(&stop).unwrap());
        let _stop = Stop(&stop);
        let mut connection = Connection::connect(&socket).unwrap();
        connection.bounded(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            connection.receive().unwrap(),
            Message::Hello { .. }
        ));

        let (reader, writer) = pipe();
        let pane = launch(&mut connection, directory.path());
        drop(writer);
        eof(reader).expect("keeper inherited the caller pipe");
        apply(
            &mut connection,
            5,
            Command::Workspace(Operation::Close(Target::Pane(pane))),
        );
    });
}

fn launch(connection: &mut Connection, cwd: &Path) -> Id {
    let session = Id::new(1).unwrap();
    let pane = Id::new(3).unwrap();
    let viewport = Geometry::new(80, 24).unwrap();
    let root = std::env::var("SystemRoot").unwrap();
    let commands = [
        Command::create(80, 24).unwrap(),
        Command::Workspace(Operation::Join { session, viewport }),
        Command::Workspace(Operation::Acquire {
            session,
            fixed: None,
        }),
        Command::Start {
            pane,
            program: Program {
                executable: Path::new(&root)
                    .join("System32/cmd.exe")
                    .to_str()
                    .unwrap()
                    .into(),
                arguments: vec!["/D".into(), "/Q".into(), "/K".into()],
                cwd: cwd.to_str().unwrap().into(),
                environment: BTreeMap::from([("SYSTEMROOT".into(), root)]),
            },
        },
    ];
    for (index, command) in commands.into_iter().enumerate() {
        apply(connection, index as u64 + 1, command);
    }
    pane
}

fn apply(connection: &mut Connection, id: u64, command: Command) {
    let request = Request::identified(id, command).unwrap();
    connection.send(&request).unwrap();
    loop {
        if let Message::Finished {
            request, result, ..
        } = connection.receive().unwrap()
        {
            assert_eq!(request, id);
            result.unwrap();
            return;
        }
    }
}
