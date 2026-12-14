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
            .is_some_and(|screen| !screen.modes.alternate)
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
        if self.offset != Point::default() || self.selection.is_some() || self.reading().is_some() {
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
        if self.history(place.pane).is_some()
            || session
                .windows()
                .any(|w| w.id() != window.id() && w.placements(canvas).is_err())
        {
            return None;
        }
        Some(*place)
    }
}
