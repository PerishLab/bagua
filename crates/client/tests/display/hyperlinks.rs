use super::{picture, setup};
use protocol::{
    Failure,
    wire::{Message, Screen},
};
use std::num::NonZeroU8;
use terminal::{Engine, Extent, Point};
use workspace::{Axis, Id, Operation, Ratio, Split, State};

#[test]
fn paired() {
    let (mut app, _) = setup();
    let pane = Id::new(3).unwrap();
    let plain = String::from_utf8(app.draw().unwrap()).unwrap();
    assert!(plain.contains("\x1b]8;;\x1b\\\x1b[0m\x1b[2J"));
    assert_eq!(plain.matches("\x1b]8;").count(), 1);

    let mut engine = Engine::new(Extent::new(100, 7).unwrap(), 0).unwrap();
    engine.feed(b"\r").unwrap();
    engine
        .feed(b"prefix \x1b]8;;https://accounts.example.com/oauth?state=xyz\x1b\\Click here\x1b]8;;\x1b\\ suffix")
        .unwrap();
    app.accept(Message::Screen {
        pane,
        state: Screen::from(&engine.snapshot()),
    })
    .unwrap();
    let frame = String::from_utf8(app.draw().unwrap()).unwrap();
    assert_eq!(
        frame
            .matches("\x1b]8;;https://accounts.example.com/oauth?state=xyz\x1b\\")
            .count(),
        1
    );
    assert_eq!(frame.matches("\x1b]8;;\x1b\\").count(), 2);
    let rendered = picture(&app);
    assert_eq!(
        rendered.links(),
        vec![String::from("https://accounts.example.com/oauth?state=xyz")]
    );
    assert_eq!(rendered.cell(Point { x: 6, y: 1 }).unwrap().link, None);
    for x in 7..17 {
        assert_eq!(
            rendered.cell(Point { x, y: 1 }).unwrap().link,
            NonZeroU8::new(1)
        );
    }
    assert_eq!(rendered.cell(Point { x: 17, y: 1 }).unwrap().link, None);
}

#[test]
fn boundaries() {
    let (mut app, mut world) = setup();
    let left = Id::new(3).unwrap();
    let right = match world
        .apply(
            app.actor(),
            Operation::Split {
                pane: left,
                split: Split {
                    axis: Axis::Columns,
                    ratio: Ratio::default(),
                },
            },
        )
        .unwrap()
    {
        workspace::Outcome::Changed(change) => change
            .created
            .into_iter()
            .find_map(|target| match target {
                workspace::Target::Pane(pane) => Some(pane),
                _ => None,
            })
            .unwrap(),
        _ => panic!("expected split pane"),
    };
    world.observe(right, State::Running).unwrap();
    app.catalog(world.snapshot()).unwrap();

    let mut first = Engine::new(Extent::new(49, 7).unwrap(), 0).unwrap();
    first.feed(b"\r").unwrap();
    first
        .feed(format!("\x1b]8;;https://left.example/path\x07{}", "L".repeat(49)).as_bytes())
        .unwrap();
    let mut second = Engine::new(Extent::new(50, 7).unwrap(), 0).unwrap();
    second
        .feed(format!("\x1b]8;;https://right.example/path\x07{}", "R".repeat(50)).as_bytes())
        .unwrap();
    app.accept(Message::Screen {
        pane: left,
        state: Screen::from(&first.snapshot()),
    })
    .unwrap();
    app.accept(Message::Screen {
        pane: right,
        state: Screen::from(&second.snapshot()),
    })
    .unwrap();

    let rendered = picture(&app);
    assert_eq!(
        rendered.links(),
        vec![
            String::from("https://left.example/path"),
            String::from("https://right.example/path"),
        ]
    );
    assert_eq!(
        rendered.cell(Point { x: 48, y: 1 }).unwrap().link,
        NonZeroU8::new(1)
    );
    assert_eq!(rendered.cell(Point { x: 49, y: 1 }).unwrap().text, "|");
    assert_eq!(rendered.cell(Point { x: 49, y: 1 }).unwrap().link, None);
    assert_eq!(
        rendered.cell(Point { x: 50, y: 1 }).unwrap().link,
        NonZeroU8::new(2)
    );
    assert_eq!(
        rendered.cell(Point { x: 99, y: 1 }).unwrap().link,
        NonZeroU8::new(2)
    );
    assert_eq!(rendered.cell(Point { x: 0, y: 0 }).unwrap().link, None);
    assert_eq!(rendered.cell(Point { x: 0, y: 7 }).unwrap().link, None);
}

#[test]
fn validation() {
    let (mut app, _) = setup();
    let pane = Id::new(3).unwrap();
    let engine = Engine::new(Extent::new(100, 7).unwrap(), 0).unwrap();
    let base = Screen::from(&engine.snapshot());

    let mut invalid = base.clone();
    invalid.links = vec![String::from("javascript:alert(1)")];
    assert_eq!(
        app.accept(Message::Screen {
            pane,
            state: invalid,
        }),
        Err(Failure::Payload)
    );

    let mut dangling = base;
    dangling.cells[0].link = NonZeroU8::new(1);
    assert_eq!(
        app.accept(Message::Screen {
            pane,
            state: dangling,
        }),
        Err(Failure::Payload)
    );
}
