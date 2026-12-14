mod support;

use support::Fixture;
use workspace::{Axis, Failure, Geometry, Id, Operation, Outcome, Ratio, Session, Split, Target};

fn session() -> Session {
    let mut session = Session::new(Id::new(1).unwrap(), Geometry::new(213, 50).unwrap());
    session
        .join(Id::new(2).unwrap(), Geometry::new(213, 50).unwrap())
        .unwrap();
    session
        .join(Id::new(3).unwrap(), Geometry::new(213, 50).unwrap())
        .unwrap();
    session
}

#[test]
fn ownership() {
    let mut session = session();
    let first = Id::new(2).unwrap();
    let other = Id::new(3).unwrap();
    session.acquire(first).unwrap();
    assert_eq!(session.acquire(other), Err(Failure::Busy));
    assert_eq!(session.controller(), Some(first));
    assert_eq!(session.transfer(other, first), Err(Failure::Observer));
    session.transfer(first, other).unwrap();
    session.detach(first);
    assert_eq!(session.controller(), Some(other));
    session.detach(other);
    assert_eq!(session.controller(), None);
    assert_eq!(session.id(), Id::new(1).unwrap());
    assert_eq!(session.geometry(), Geometry::new(213, 50).unwrap());
}

#[test]
fn geometry() {
    let mut session = session();
    let first = Id::new(2).unwrap();
    let other = Id::new(3).unwrap();
    let narrow = Geometry::new(80, 24).unwrap();
    session.acquire(first).unwrap();
    assert_eq!(session.resize(other, narrow), Err(Failure::Observer));
    assert_eq!(session.geometry(), Geometry::new(213, 50).unwrap());
    session.fixed(first, narrow).unwrap();
    assert_eq!(
        session.resize(first, Geometry::new(160, 40).unwrap()),
        Ok(narrow)
    );
    session
        .automatic(first, Geometry::new(160, 40).unwrap())
        .unwrap();
    assert_eq!(session.geometry(), Geometry::new(160, 40).unwrap());
    assert_eq!(session.resize(first, narrow), Ok(narrow));
}

#[test]
fn delegates() {
    let mut session = session();
    let first = Id::new(2).unwrap();
    let delegate = Id::new(4).unwrap();
    let viewport = Geometry::new(213, 50).unwrap();
    session.acquire(first).unwrap();
    session.manage(delegate, viewport, Some(9)).unwrap();
    assert_eq!(session.acting(first), Ok((true, None)));
    assert_eq!(session.acting(delegate), Ok((false, Some(9))));
    assert_eq!(session.acting(Id::new(3).unwrap()), Err(Failure::Observer));
    assert_eq!(session.focused(), None);
    session.detach(delegate);
    assert_eq!(session.acting(delegate), Err(Failure::Observer));
}

#[test]
fn lease() {
    let viewport = Geometry::new(81, 25).unwrap();
    let mut fixture = Fixture::new(viewport);
    let session = fixture.creation.session;
    let focused = fixture.creation.pane;
    let observer = Id::new(2000).unwrap();
    let delegate = Id::new(3000).unwrap();
    fixture
        .world
        .apply(observer, Operation::Join { session, viewport })
        .unwrap();
    fixture
        .world
        .apply(
            delegate,
            Operation::Manage {
                session,
                viewport,
                lease: None,
            },
        )
        .unwrap();
    assert_eq!(
        fixture.world.apply(observer, Operation::Window(session)),
        Err(Failure::Observer)
    );
    let selected = fixture.world.session(session).unwrap().selected();
    let Outcome::Changed(created) = fixture
        .world
        .apply(delegate, Operation::Window(session))
        .unwrap()
    else {
        panic!();
    };
    let Target::Pane(idle) = created.created[1] else {
        panic!();
    };
    assert_eq!(fixture.world.session(session).unwrap().selected(), selected);
    assert_eq!(
        fixture.world.apply(
            delegate,
            Operation::Lock {
                pane: focused,
                expires: None
            }
        ),
        Err(Failure::Busy)
    );
    assert_eq!(fixture.world.input(delegate, focused), Err(Failure::Busy));
    let Outcome::Changed(locked) = fixture
        .world
        .apply(
            delegate,
            Operation::Lock {
                pane: idle,
                expires: None,
            },
        )
        .unwrap()
    else {
        panic!();
    };
    let lease = locked.lease.unwrap();
    assert_eq!(lease.holder, delegate);
    assert_eq!(fixture.apply(Operation::Focus(idle)), Err(Failure::Busy));
    assert_eq!(
        fixture.apply(Operation::Close(Target::Pane(idle))),
        Err(Failure::Busy)
    );
    let holder = Id::new(4000).unwrap();
    fixture
        .world
        .apply(
            holder,
            Operation::Manage {
                session,
                viewport,
                lease: Some(lease.generation),
            },
        )
        .unwrap();
    fixture
        .world
        .apply(
            holder,
            Operation::Unlock {
                pane: idle,
                force: false,
            },
        )
        .unwrap();
    assert!(fixture.world.pane(idle).unwrap().lease().is_none());
    let split = Split {
        axis: Axis::Columns,
        ratio: Ratio::default(),
    };
    assert_eq!(
        fixture
            .world
            .apply(holder, Operation::Split { pane: idle, split }),
        Err(Failure::Busy)
    );
    let extra = fixture.split(focused, Axis::Columns);
    assert_eq!(
        fixture.world.session(session).unwrap().focused(),
        Some(extra)
    );
}

#[test]
fn expiry() {
    let viewport = Geometry::new(81, 25).unwrap();
    let mut fixture = Fixture::new(viewport);
    let session = fixture.creation.session;
    let delegate = Id::new(3000).unwrap();
    let other = Id::new(4000).unwrap();
    fixture
        .world
        .apply(
            delegate,
            Operation::Manage {
                session,
                viewport,
                lease: None,
            },
        )
        .unwrap();
    fixture
        .world
        .apply(
            other,
            Operation::Manage {
                session,
                viewport,
                lease: None,
            },
        )
        .unwrap();
    let Outcome::Changed(created) = fixture
        .world
        .apply(delegate, Operation::Window(session))
        .unwrap()
    else {
        panic!();
    };
    let Target::Pane(idle) = created.created[1] else {
        panic!();
    };
    fixture
        .world
        .apply(
            delegate,
            Operation::Lock {
                pane: idle,
                expires: None,
            },
        )
        .unwrap();
    fixture.world.disconnect(delegate).unwrap();
    assert!(fixture.world.pane(idle).unwrap().lease().is_none());
    fixture
        .world
        .apply(
            other,
            Operation::Lock {
                pane: idle,
                expires: Some(10),
            },
        )
        .unwrap();
    assert!(fixture.world.expire(10).unwrap());
    assert!(fixture.world.pane(idle).unwrap().lease().is_none());
    fixture
        .world
        .apply(
            other,
            Operation::Lock {
                pane: idle,
                expires: None,
            },
        )
        .unwrap();
    assert_eq!(
        fixture.world.apply(
            delegate,
            Operation::Unlock {
                pane: idle,
                force: true
            }
        ),
        Err(Failure::Observer)
    );
    fixture
        .apply(Operation::Unlock {
            pane: idle,
            force: true,
        })
        .unwrap();
    assert!(fixture.world.pane(idle).unwrap().lease().is_none());
}
