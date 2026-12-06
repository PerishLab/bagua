use crate::{Extent, callback::Reset, events::Events, links};

pub(crate) struct Stream {
    parser: vte::Parser,
    links: links::Links,
}

impl Stream {
    pub fn new(extent: Extent) -> Self {
        Self {
            parser: vte::Parser::default(),
            links: links::Links::new(extent),
        }
    }

    pub fn process(&mut self, target: &mut vt100::Parser<Events>, bytes: &[u8]) -> u64 {
        let mut reset = Reset::default();
        let mut epochs = 0;
        for byte in bytes {
            let piece = std::slice::from_ref(byte);
            self.parser.advance(&mut reset, piece);
            self.links.step(target, *byte);
            if reset.clear {
                if !target.screen().alternate_screen() {
                    target.callbacks_mut().history.clear();
                    epochs += 1;
                }
                if reset.reset {
                    target.callbacks_mut().keyboard = Default::default();
                    target.callbacks_mut().synchronized = false;
                    target.callbacks_mut().held = 0;
                }
                reset = Reset::default();
            }
        }
        epochs
    }

    pub fn resize(&mut self, screen: &vt100::Screen, extent: Extent) {
        self.links.resize(screen, extent);
    }

    pub fn table(&self, screen: &vt100::Screen) -> links::Table {
        self.links.table(screen)
    }
}
