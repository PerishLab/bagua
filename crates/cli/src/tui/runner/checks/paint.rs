use super::*;
use protocol::wire::{Patch, Screen};
use terminal::{Engine, Extent, Revision};

fn picture() -> Screen {
    let engine = Engine::new(Extent::new(80, 24).unwrap(), 64).unwrap();
    Screen::from(&engine.snapshot())
}

fn screen(runner: &mut Runner, mut state: Screen, revision: u64, now: Instant) {
    let pane = runner.app.focus().unwrap();
    state.revision = Revision::new(revision);
    runner
        .presentation
        .accept(&mut runner.app, Message::Screen { pane, state }, now)
        .unwrap();
}

#[test]
fn stream() {
    let (mut runner, _, _) = setup();
    let pane = runner.app.focus().unwrap();
    let mut engine = Engine::new(Extent::new(80, 24).unwrap(), 64).unwrap();
    let mut prior = Screen::from(&engine.snapshot());
    let start = Instant::now();
    runner.size = (80, 24);
    runner.presentation = Presentation::new(start);
    screen(&mut runner, prior.clone(), 1, start);

    for index in 0..48 {
        let input = start + Duration::from_millis(25 * (index + 1));
        runner.presentation.input(pane, input);
        runner.app.status("Unrelated presentation");
        assert!(runner.cadence(input).is_zero());
        runner.presentation.paint(&runner.app, runner.size, input);

        let update = input + Duration::from_millis(1);
        screen(&mut runner, prior, index + 1, update);
        assert_eq!(runner.cadence(update), Duration::from_millis(15));
        engine.feed(b"x").unwrap();
        prior = Screen::from(&engine.snapshot());
        screen(&mut runner, prior.clone(), index + 2, update);
        assert!(runner.cadence(update).is_zero());
        runner.presentation.paint(&runner.app, runner.size, update);
        assert_eq!(runner.cadence(update), Duration::from_millis(16));
    }
}

#[test]
fn focus() {
    let (mut runner, _, mut world) = setup();
    let actor = Id::new(100).unwrap();
    let pane = runner.app.focus().unwrap();
    world
        .apply(actor, Operation::Window(runner.app.target()))
        .unwrap();
    runner.app.catalog(world.snapshot()).unwrap();
    let other = runner.app.focus().unwrap();
    world.apply(actor, Operation::Focus(pane)).unwrap();
    runner.app.catalog(world.snapshot()).unwrap();
    let start = Instant::now();
    let time = |millis| start + Duration::from_millis(millis);
    runner.presentation = Presentation::new(start);
    runner.presentation.input(pane, time(1));
    runner
        .presentation
        .accept(
            &mut runner.app,
            Message::Screen {
                pane: other,
                state: picture(),
            },
            time(2),
        )
        .unwrap();
    assert_eq!(runner.cadence(time(2)), Duration::from_millis(14));

    world.apply(actor, Operation::Focus(other)).unwrap();
    runner
        .presentation
        .accept(&mut runner.app, Message::Catalog(world.snapshot()), time(3))
        .unwrap();
    assert_eq!(runner.app.focus(), Some(other));
    world.apply(actor, Operation::Focus(pane)).unwrap();
    runner
        .presentation
        .accept(&mut runner.app, Message::Catalog(world.snapshot()), time(4))
        .unwrap();
    screen(&mut runner, picture(), 1, time(5));
    assert_eq!(runner.cadence(time(5)), Duration::from_millis(11));
}

#[test]
fn burst() {
    let (mut runner, _, _) = setup();
    let pane = runner.app.focus().unwrap();
    let picture = picture();
    let start = Instant::now();
    let time = |millis| start + Duration::from_millis(millis);
    runner.presentation = Presentation::new(start);
    screen(&mut runner, picture.clone(), 1, start);
    runner.presentation.input(pane, time(1));
    let mut state = Patch {
        bytes: 1,
        unsupported: 0,
        bells: 0,
        base: Revision::new(1),
        revision: Revision::new(2),
        extent: picture.extent,
        cursor: picture.cursor,
        modes: picture.modes,
        wrapped: picture.wrapped.clone(),
        rows: Vec::new(),
    };
    for index in 0..2 {
        if index == 1 {
            state.rows.push(protocol::wire::Span {
                row: 1,
                start: 0,
                cells: vec![picture.cells[0]],
            });
        }
        runner
            .presentation
            .accept(
                &mut runner.app,
                Message::Patch {
                    pane,
                    state: state.clone(),
                },
                time(1),
            )
            .unwrap();
        assert_eq!(runner.cadence(time(1)), Duration::from_millis(15));
        state.base = state.revision;
        state.revision = Revision::new(3 + index);
    }
    state.rows[0].row = state.cursor.position.y;
    runner
        .presentation
        .accept(&mut runner.app, Message::Patch { pane, state }, time(2))
        .unwrap();
    assert!(runner.cadence(time(2)).is_zero());
    runner.presentation.paint(&runner.app, runner.size, time(2));

    runner.presentation.input(pane, time(3));
    screen(&mut runner, picture.clone(), 5, time(4));
    assert_eq!(runner.cadence(time(4)), Duration::from_millis(6));
    assert!(runner.cadence(time(10)).is_zero());
    runner
        .presentation
        .paint(&runner.app, runner.size, time(10));

    runner.presentation.input(pane, time(19));
    runner.presentation.input(pane, time(45));
    runner
        .presentation
        .paint(&runner.app, runner.size, time(50));
    screen(&mut runner, picture.clone(), 6, time(51));
    assert!(runner.cadence(time(51)).is_zero());
    runner
        .presentation
        .paint(&runner.app, runner.size, time(51));
    runner
        .presentation
        .paint(&runner.app, runner.size, time(67));

    screen(&mut runner, picture.clone(), 7, time(77));
    assert!(runner.cadence(time(77)).is_zero());
    runner
        .presentation
        .paint(&runner.app, runner.size, time(77));
    runner
        .presentation
        .paint(&runner.app, runner.size, time(155));

    screen(&mut runner, picture, 8, time(165));
    assert_eq!(runner.cadence(time(165)), Duration::from_millis(6));
    assert!(runner.cadence(time(171)).is_zero());
    runner
        .presentation
        .paint(&runner.app, runner.size, time(171));
    assert_eq!(runner.cadence(time(171)), Duration::from_millis(16));
}
