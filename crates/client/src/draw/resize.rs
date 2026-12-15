use crate::App;
use terminal::Point;
use workspace::{Placement, Sizing};

impl App {
    pub fn projecting(&self) -> bool {
        self.projection().is_some()
    }

    pub fn deferring(&self) -> bool {
        let Some(place) = self.projection() else {
            return false;
        };
        let Some(session) = self.session() else {
            return false;
        };
        if self.geometry().rows() >= session.geometry().rows() {
            return false;
        }
        self.screen(place.pane)
            .is_none_or(|screen| !screen.modes.alternate)
    }

    pub(crate) fn projection(&self) -> Option<Placement> {
        let session = self.session()?;
        let geometry = self.geometry();
        if session.controller() != Some(self.actor)
            || !matches!(session.sizing(), Sizing::Automatic(_))
        {
            return None;
        }
        if geometry == session.geometry() || geometry.columns() != session.geometry().columns() {
            return None;
        }
        if self.offset != Point::default() || self.reading().is_some() {
            return None;
        }
        let window = session
            .windows()
            .find(|w| Some(w.id()) == session.selected())?;
        let mut canvas = session.canvas();
        canvas.geometry = geometry;
        let places = window.placements(canvas).ok()?;
        let [place] = places.as_slice() else {
            return None;
        };
        if session
            .windows()
            .any(|w| w.id() != window.id() && w.placements(canvas).is_err())
        {
            return None;
        }
        Some(*place)
    }
}

#[cfg(test)]
mod checks {
    use super::*;
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use protocol::{
        Command,
        wire::{Message, Screen},
    };
    use terminal::Extent;
    use workspace::{Entry, Geometry, Id, Operation, World};

    #[test]
    fn switching() {
        let actor = Id::new(100).unwrap();
        let mut world = World::default();
        world
            .apply(
                actor,
                Operation::Enter(Entry {
                    name: "workspace".into(),
                    viewport: Geometry::new(100, 46).unwrap(),
                    create: true,
                    observe: false,
                    fixed: false,
                }),
            )
            .unwrap();
        let session = Id::new(1).unwrap();
        world.apply(actor, Operation::Window(session)).unwrap();
        let first = Id::new(3).unwrap();
        let second = Id::new(5).unwrap();
        world.apply(actor, Operation::Focus(first)).unwrap();

        let mut app = App::new(actor, session, Extent::new(100, 46).unwrap());
        app.catalog(world.snapshot()).unwrap();

        let mut primary = terminal::Engine::new(Extent::new(100, 46).unwrap(), 0).unwrap();
        primary.feed(b"hello").unwrap();
        app.accept(Message::Screen {
            pane: first,
            state: Screen::from(&primary.snapshot()),
        })
        .unwrap();

        app.resize(Extent::new(100, 27).unwrap());
        assert!(app.projecting());
        assert!(app.deferring());

        let row = if app.decor.status.inset() > 0 {
            0
        } else {
            app.geometry().rows()
        };
        let column = (0..100)
            .find(|&column| app.bars()[0].target(column) == Some(second))
            .expect("second window tab");
        let commands = app
            .mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            })
            .unwrap();
        assert_eq!(commands, vec![Command::Workspace(Operation::Focus(second))]);

        let body = app
            .mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: 0,
                row: app.decor.status.inset(),
                modifiers: KeyModifiers::NONE,
            })
            .unwrap();
        assert!(body.is_empty());

        let scroll = app
            .mouse(MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column: 0,
                row: app.decor.status.inset(),
                modifiers: KeyModifiers::NONE,
            })
            .unwrap();
        assert!(matches!(scroll.as_slice(), [Command::History { pane, .. }] if *pane == first));
        assert!(app.deferring());

        world.apply(actor, Operation::Focus(second)).unwrap();
        app.catalog(world.snapshot()).unwrap();
        assert!(app.screen(second).is_none());
        assert!(app.deferring());

        let mut alternate = terminal::Engine::new(Extent::new(100, 46).unwrap(), 0).unwrap();
        alternate.feed(b"\x1b[?1049h").unwrap();
        app.accept(Message::Screen {
            pane: second,
            state: Screen::from(&alternate.snapshot()),
        })
        .unwrap();
        assert!(!app.deferring());
    }
}
