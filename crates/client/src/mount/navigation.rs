use super::*;
use crossterm::event::KeyCode;

impl App {
    pub(crate) fn browse(&mut self, pane: Id, provider: Option<String>) {
        let Some(binding) = self.mounts.bindings.get(&pane) else {
            self.status("No selected session for this pane");
            return;
        };
        let Some(source) = binding.source.as_ref() else {
            let message = binding.front.as_ref().map_or_else(
                || "No selected session for this pane".into(),
                |_| caption::label(&binding.front),
            );
            self.status(message);
            return;
        };
        let provider = provider.or_else(|| {
            binding
                .additional
                .is_empty()
                .then(|| source.provider.clone())
        });
        let mut reader = Reader::new(binding.scope.clone(), provider);
        if reader.provider.is_none() {
            reader.menu(binding);
        }
        self.cancel();
        self.live();
        self.mounts.reader = Some(reader);
        self.dirty = true;
    }

    pub fn navigate(&mut self, key: KeyCode) {
        let Some(reader) = &mut self.mounts.reader else {
            return;
        };
        let pane = reader.scope.pane;
        let Some(binding) = self.mounts.bindings.get(&pane) else {
            return;
        };
        if reader.scope == binding.scope {
            if key == KeyCode::Char('i')
                && let Some(source) = &binding.source
            {
                let name = reader.provider.as_deref().or_else(|| reader.selected());
                let selected = binding.domains().find(|(n, _)| Some(*n) == name);
                if let Some((name, state)) = selected {
                    self.status(format!(
                        "{} {}/{}/{} · {name} · {}",
                        caption::label(&binding.front),
                        source.origin.runtime,
                        source.origin.namespace,
                        source.origin.session,
                        caption::stamp(state)
                    ));
                }
                return;
            }
            if reader.provider.is_none() && key == KeyCode::Enter {
                if let Some(name) = reader.selected() {
                    *reader = Reader::new(binding.scope.clone(), Some(name.to_owned()));
                }
                self.dirty = true;
                return;
            }
            let menu = reader.root() && !binding.additional.is_empty();
            if menu
                && matches!(key, KeyCode::Backspace | KeyCode::PageUp)
                && let Some(name) = reader.provider.take()
            {
                *reader = Reader::new(binding.scope.clone(), None);
                reader.menu(binding);
                reader.highlight(&name);
                self.dirty = true;
                return;
            }
            if reader.provider.is_none() && key == KeyCode::Char('r') {
                reader.menu(binding);
                return;
            }
        }
        if !reader.key(key) {
            self.mounts.reader = None;
        }
        self.dirty = true;
    }
}
