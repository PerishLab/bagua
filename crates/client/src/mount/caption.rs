use super::*;
use protocol::wire::mount::{Front, Summary};
use std::ops::Range;

pub(super) fn label(front: &Option<Front>) -> String {
    match front {
        Some(Front::Confirmed(t)) => format!(
            "Last seen {:02}:{:02}:{:02}Z",
            t / 3600 % 24,
            t / 60 % 60,
            t % 60
        ),
        Some(Front::Lost) => "Frontend disconnected · session unknown".into(),
        Some(Front::Waiting) => "Awaiting snapshot · session unknown".into(),
        None => "Selected session".into(),
    }
}

pub(super) fn stamp(state: &Summary) -> String {
    state.confirmed.map_or_else(
        || "pending".into(),
        |t| {
            format!(
                "confirmed {:02}:{:02}:{:02}Z",
                t / 3600 % 24,
                t / 60 % 60,
                t % 60
            )
        },
    )
}

pub(super) fn status(state: &Summary) -> &str {
    state.error.as_deref().unwrap_or(&state.summary)
}

impl App {
    pub(crate) fn captions(&self, pane: Id, span: Range<u16>) -> Vec<(Range<u16>, &str, String)> {
        let Some(binding) = self.mounts.bindings.get(&pane) else {
            return Vec::new();
        };
        let Some(source) = &binding.source else {
            return binding
                .front
                .as_ref()
                .map(|_| (span, "", label(&binding.front)))
                .into_iter()
                .collect();
        };
        let mut session: String = source.origin.session.chars().take(12).collect();
        if session != source.origin.session {
            session.push('…');
        }
        let prefix = label(&binding.front);
        let count = binding.additional.len() + 1;
        let width = usize::from(span.end.saturating_sub(span.start));
        let edge = |i| span.start + (width * i / count) as u16;
        binding
            .domains()
            .enumerate()
            .map(|(i, (name, state))| {
                let label = if count == 1 {
                    format!(
                        "{prefix} {session} · {name} · {} · {}",
                        status(state),
                        stamp(state)
                    )
                } else if binding.front.is_some() {
                    format!(
                        "{name} · {prefix} {session} · {} · {}",
                        status(state),
                        stamp(state)
                    )
                } else {
                    format!("{name} · {} · {session} · {}", status(state), stamp(state))
                };
                (edge(i)..edge(i + 1), name, label)
            })
            .collect()
    }
}
