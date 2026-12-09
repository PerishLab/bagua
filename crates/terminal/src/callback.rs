use crate::engine::Performer;

impl vte::Perform for Performer<'_> {
    fn print(&mut self, value: char) {
        self.character(value);
    }

    fn execute(&mut self, byte: u8) {
        self.control(byte);
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _: bool, byte: u8) {
        self.escape(intermediates, byte);
    }

    fn csi_dispatch(&mut self, params: &vte::Params, intermediates: &[u8], _: bool, action: char) {
        self.sequence(params, intermediates, action);
    }
}
