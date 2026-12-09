use client::{App, View};
use protocol::{
    Failure, Frame,
    wire::{Message, Patch, Screen, Span},
};
use terminal::{Engine, Extent, Point, Revision};
use workspace::{Geometry, Id, Operation, Target, World};

fn target() -> Target {
    Target::Pane(Id::new(1).unwrap())
}

#[test]
fn independent() {
    let content = Extent::new(213, 50).unwrap();
    let small = View::new(target(), Extent::new(80, 24).unwrap());
    let large = View::new(target(), Extent::new(240, 60).unwrap());
    assert_eq!(small.crop(content, 107, 0), Extent::new(80, 24));
    assert_eq!(large.crop(content, 107, 0), Extent::new(106, 50));
    assert_eq!(small.crop(content, 214, 0), None);
    assert_eq!(content, Extent::new(213, 50).unwrap());
}

#[test]
fn synchronization() {
    let mut view = View::new(target(), Extent::new(80, 24).unwrap());
    let mut engine = Engine::new(Extent::new(80, 24).unwrap(), 0).unwrap();
    engine.feed(b"A").unwrap();
    engine.feed(b"B").unwrap();
    let revision = engine.revision();
    view.accept(Frame::snapshot(target(), engine.snapshot()))
        .unwrap();
    view.resize(Extent::new(160, 50).unwrap());
    assert_eq!(view.revision(), Some(revision));
    assert_eq!(view.state().unwrap().contents(), "AB");
    engine.feed(b"C").unwrap();
    let mut frame = Frame::snapshot(target(), engine.snapshot());
    frame.update.base = Some(Revision::new(1));
    assert_eq!(view.accept(frame), Err(Failure::Baseline));
    let mut frame = Frame::snapshot(target(), engine.snapshot());
    frame.update.revision = Revision::new(4);
    assert_eq!(view.accept(frame), Err(Failure::Payload));
    let foreign = Frame::snapshot(Target::Pane(Id::new(2).unwrap()), engine.snapshot());
    assert_eq!(view.accept(foreign), Err(Failure::Target));
    assert_eq!(view.state().unwrap().contents(), "AB");
    assert_eq!(view.revision(), Some(revision));
    view.accept(Frame::snapshot(target(), engine.snapshot()))
        .unwrap();
    engine.feed(b"D").unwrap();
    assert_eq!(view.state().unwrap().contents(), "ABC");
}

#[test]
fn patching() {
    let actor = Id::new(100).unwrap();
    let mut world = World::default();
    let geometry = Geometry::new(8, 3).unwrap();
    let created = world.create(geometry).unwrap();
    world
        .apply(
            actor,
            Operation::Join {
                session: created.session,
                viewport: geometry,
            },
        )
        .unwrap();
    let mut app = App::new(actor, created.session, Extent::new(8, 3).unwrap());
    app.catalog(world.snapshot()).unwrap();
    let mut engine = Engine::new(Extent::new(8, 3).unwrap(), 20).unwrap();
    let pane = created.pane;

    engine.feed(b"hello").unwrap();
    let base = engine.revision();
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();
    assert!(app.missing().is_empty());

    engine.feed(b"!").unwrap();
    let snap = engine.snapshot();
    let patch = Patch {
        bytes: 6,
        unsupported: 0,
        bells: 0,
        base,
        revision: snap.revision(),
        extent: snap.extent(),
        cursor: snap.cursor(),
        modes: snap.modes(),
        wrapped: vec![false; 3],
        rows: vec![Span {
            row: 0,
            start: 5,
            cells: vec![snap.cell(Point { x: 5, y: 0 }).unwrap()],
        }],
    };
    app.accept(Message::Patch {
        pane,
        state: patch.clone(),
    })
    .unwrap();
    assert_eq!(app.screen(pane).unwrap().cells[5].text, "!");
    assert_eq!(app.screen(pane).unwrap().bytes, 6);

    let mut gap = patch;
    gap.base = Revision::new(99);
    gap.revision = Revision::new(100);
    app.accept(Message::Patch { pane, state: gap }).unwrap();
    assert_eq!(app.missing(), vec![pane]);

    let mut fresh = Screen::from(&snap);
    fresh.revision = Revision::new(100);
    app.accept(Message::Screen { pane, state: fresh }).unwrap();
    assert!(app.missing().is_empty());
}
