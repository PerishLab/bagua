use super::Host;
use protocol::{
    Failure, Status,
    wire::{Message, Reaped},
};
use std::{
    collections::BTreeSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};
use workspace::Id;

fn digit(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        _ => None,
    }
}

pub(super) fn parse(name: &str) -> Option<(u64, [u8; 16])> {
    let rest = name.strip_prefix("pane-")?.strip_suffix(".sock")?;
    let (pane, hex) = rest.rsplit_once('-')?;
    if hex.len() != 32 {
        return None;
    }
    let id = pane.parse::<u64>().ok()?;
    if pane != id.to_string() {
        return None;
    }
    let mut instance = [0u8; 16];
    let bytes = hex.as_bytes();
    for (index, slot) in instance.iter_mut().enumerate() {
        let high = digit(*bytes.get(index * 2)?)?;
        let low = digit(*bytes.get(index * 2 + 1)?)?;
        *slot = (high << 4) | low;
    }
    Some((id, instance))
}

fn listed(dir: &Path) -> Vec<(PathBuf, u64, [u8; 16])> {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some((pane, instance)) = parse(name) else {
            continue;
        };
        let path = dir.join(name);
        let Ok(kind) = fs::symlink_metadata(&path) else {
            continue;
        };
        if kind.file_type().is_symlink() || kind.is_dir() {
            continue;
        }
        found.push((path, pane, instance));
    }
    found
}

impl Host {
    pub(in crate::host) fn orphans(&self) -> Vec<(PathBuf, [u8; 16])> {
        let Some(socket) = &self.socket else {
            return Vec::new();
        };
        let Some(parent) = socket.parent() else {
            return Vec::new();
        };
        let owned: BTreeSet<[u8; 16]> = self
            .panes
            .values()
            .filter_map(|pane| {
                pane.process
                    .as_ref()
                    .and_then(crate::keeper::Runner::record)
                    .map(|keeper| keeper.instance)
            })
            .collect();
        listed(&parent.join("keepers"))
            .into_iter()
            .filter(|(_, pane, instance)| {
                !owned.contains(instance)
                    && Id::new(*pane).is_none_or(|id| !self.launches.contains_key(&id))
            })
            .map(|(path, _, instance)| (path, instance))
            .collect()
    }

    pub(super) fn purge(&mut self, actor: Id, request: u64) -> Result<(), Failure> {
        if self.draining || !self.launches.is_empty() {
            return Err(Failure::Pending);
        }
        let mut summary = Reaped::default();
        for (path, instance) in self.orphans() {
            match crate::keeper::Client::attach(&path, instance, Duration::from_millis(500)) {
                Ok(mut client) => {
                    let _ = client.retire();
                    drop(client);
                    let _ = fs::remove_file(&path);
                    summary.terminated = summary.terminated.saturating_add(1);
                }
                Err(_) => match fs::remove_file(&path) {
                    Ok(()) => summary.removed = summary.removed.saturating_add(1),
                    Err(error) if error.kind() == ErrorKind::NotFound => {
                        summary.removed = summary.removed.saturating_add(1);
                    }
                    Err(_) => summary.failed = summary.failed.saturating_add(1),
                },
            }
        }
        self.reply(actor, request, Ok(Status::Admitted))?;
        self.deliver(actor, Message::Reaped { request, summary })?;
        self.complete(actor, request, Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::{Host, parse};
    use protocol::{Command, Request, wire::Message};
    use std::fs;

    fn hex(bytes: &[u8; 16]) -> String {
        let mut out = String::with_capacity(32);
        for byte in bytes {
            use std::fmt::Write;
            let _ = write!(&mut out, "{byte:02x}");
        }
        out
    }

    fn sock(dir: &std::path::Path, pane: u64, instance: [u8; 16]) -> std::path::PathBuf {
        let keepers = dir.join("keepers");
        fs::create_dir_all(&keepers).unwrap();
        let path = keepers.join(format!("pane-{pane}-{}.sock", hex(&instance)));
        fs::write(&path, []).unwrap();
        path
    }

    fn status(host: &mut Host, actor: workspace::Id, request: u64) -> u32 {
        host.submit(
            actor,
            Request::identified(request, Command::Status).unwrap(),
        )
        .unwrap();
        let mut orphans = None;
        while let Some(bytes) = host.output(actor) {
            let count = bytes.len();
            if let Message::Status { state, .. } = protocol::wire::unpack(&bytes[4..]).unwrap() {
                orphans = Some(state.orphans);
            }
            host.consume(actor, count);
        }
        orphans.unwrap()
    }

    #[test]
    fn names() {
        let instance = [0xab; 16];
        let name = format!("pane-3-{}.sock", hex(&instance));
        assert_eq!(parse(&name), Some((3, instance)));
        assert!(parse("pane-3-ABABABABABABABABABABABABABABABAB.sock").is_none());
        assert!(parse("keep-3-abababababababababababababababab.sock").is_none());
        assert!(parse(&format!("pane-3-{}.path", hex(&instance))).is_none());
        assert!(parse(&format!("pane-3a-{}.sock", hex(&instance))).is_none());
        assert!(parse(&format!("pane-03-{}.sock", hex(&instance))).is_none());
        assert!(parse(&format!("pane--{}.sock", hex(&instance))).is_none());
        assert!(parse("pane-3-abab.sock").is_none());
    }

    #[test]
    fn stale() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("host.sock");
        let first = sock(dir.path(), 3, [1; 16]);
        let second = sock(dir.path(), 4, [2; 16]);
        fs::write(dir.path().join("keepers").join("other.txt"), []).unwrap();
        let mut host = Host::new().bound(socket);
        let actor = host.connect().unwrap();
        assert_eq!(status(&mut host, actor, 1), 2);
        host.submit(actor, Request::identified(2, Command::Reap).unwrap())
            .unwrap();
        let mut summary = None;
        while let Some(bytes) = host.output(actor) {
            let count = bytes.len();
            if let Message::Reaped { summary: value, .. } =
                protocol::wire::unpack(&bytes[4..]).unwrap()
            {
                summary = Some(value);
            }
            host.consume(actor, count);
        }
        let summary = summary.unwrap();
        assert_eq!(summary.removed, 2);
        assert_eq!(summary.terminated, 0);
        assert_eq!(summary.failed, 0);
        assert!(!first.exists());
        assert!(!second.exists());
        assert_eq!(status(&mut host, actor, 3), 0);
    }

    #[test]
    fn pending() {
        let mut host = Host::new().bound(std::path::PathBuf::from("/tmp/host.sock"));
        host.draining = true;
        let actor = host.connect().unwrap();
        assert_eq!(
            host.submit(actor, Request::identified(1, Command::Reap).unwrap()),
            Ok(())
        );
        let mut refused = false;
        while let Some(bytes) = host.output(actor) {
            let count = bytes.len();
            if let Message::Reply(reply) = protocol::wire::unpack(&bytes[4..]).unwrap() {
                refused = reply.result == Err(protocol::Failure::Pending);
            }
            host.consume(actor, count);
        }
        assert!(refused);
    }
}
