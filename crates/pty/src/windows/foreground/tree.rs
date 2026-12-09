use super::{super::handle::Handle, proc::Target};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    mem::{size_of, zeroed},
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

const CAP: usize = 256;
const WIDE: usize = 260;

struct Node {
    pid: u32,
    parent: u32,
    wide: [u16; WIDE],
    length: usize,
}

impl Node {
    fn from(entry: &PROCESSENTRY32W) -> Self {
        let length = entry
            .szExeFile
            .iter()
            .position(|code| *code == 0)
            .unwrap_or(entry.szExeFile.len());
        Self {
            pid: entry.th32ProcessID,
            parent: entry.th32ParentProcessID,
            wide: entry.szExeFile,
            length,
        }
    }

    fn text(&self) -> &[u16] {
        &self.wide[..self.length]
    }
}

struct Best {
    depth: usize,
    started: u64,
    index: usize,
    target: Target,
}

pub(super) fn select(root: u32, baseline: u64) -> io::Result<(Target, Option<String>)> {
    let nodes = snapshot()?;
    let candidates = descendants(&nodes, root);
    let mut best: Option<Best> = None;
    for (index, depth) in candidates {
        let pid = nodes[index].pid;
        let Ok(candidate) = Target::open(pid) else {
            continue;
        };
        let Ok(stamp) = candidate.stamp() else {
            continue;
        };
        if stamp.started < baseline {
            continue;
        }
        let rank = (depth, stamp.started);
        if best
            .as_ref()
            .is_none_or(|current| rank > (current.depth, current.started))
        {
            best = Some(Best {
                depth,
                started: stamp.started,
                index,
                target: candidate,
            });
        }
    }
    match best {
        Some(chosen) => Ok((chosen.target, exe(nodes[chosen.index].text()))),
        None => {
            let image = nodes
                .iter()
                .rfind(|node| node.pid == root)
                .and_then(|node| exe(node.text()));
            Ok((Target::open(root)?, image))
        }
    }
}

fn snapshot() -> io::Result<Vec<Node>> {
    let handle = Handle::new(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut items = Vec::new();
    if unsafe { Process32FirstW(handle.raw(), &mut entry) } == 0 {
        return Err(io::Error::last_os_error());
    }
    loop {
        items.push(Node::from(&entry));
        if unsafe { Process32NextW(handle.raw(), &mut entry) } == 0 {
            break;
        }
    }
    Ok(items)
}

fn exe(wide: &[u16]) -> Option<String> {
    String::from_utf16(wide).ok()
}

fn console(wide: &[u16]) -> bool {
    equal(wide, b"conhost.exe") || equal(wide, b"openconsole.exe")
}

fn equal(wide: &[u16], ascii: &[u8]) -> bool {
    wide.len() == ascii.len()
        && wide
            .iter()
            .zip(ascii)
            .all(|(&code, &byte)| code < 128 && (code as u8).eq_ignore_ascii_case(&byte))
}

fn descendants(nodes: &[Node], root: u32) -> Vec<(usize, usize)> {
    let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
    for (index, node) in nodes.iter().enumerate() {
        if node.pid == 0 || node.pid == node.parent {
            continue;
        }
        children.entry(node.parent).or_default().push(index);
    }
    let mut seen = HashSet::from([root]);
    let mut queue = VecDeque::from([(root, 0usize)]);
    let mut found = Vec::new();
    while let Some((current, depth)) = queue.pop_front() {
        let Some(next) = children.get(&current) else {
            continue;
        };
        for &index in next {
            let node = &nodes[index];
            if console(node.text()) {
                continue;
            }
            if seen.len() >= CAP {
                return found;
            }
            if seen.insert(node.pid) {
                found.push((index, depth + 1));
                queue.push_back((node.pid, depth + 1));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{CAP, Node, WIDE, console, descendants, exe};

    fn make(pid: u32, parent: u32, name: &str) -> Node {
        let mut wide = [0u16; WIDE];
        let units: Vec<u16> = name.encode_utf16().collect();
        let length = units.len().min(WIDE);
        wide[..length].copy_from_slice(&units[..length]);
        Node {
            pid,
            parent,
            wide,
            length,
        }
    }

    #[test]
    fn subtree() {
        let mut invalid = Node {
            pid: 999,
            parent: 888,
            wide: [0u16; WIDE],
            length: 1,
        };
        invalid.wide[0] = 0xD800;
        let nodes = vec![
            make(10, 1, "cmd.exe"),
            make(11, 10, "ConHost.EXE"),
            make(12, 11, "hidden.exe"),
            make(13, 10, "OpenConsole.exe"),
            make(14, 13, "nested.exe"),
            make(20, 10, "powershell.exe"),
            make(21, 20, "python.exe"),
            make(30, 1, "unrelated.exe"),
            make(40, 40, "loop.exe"),
            invalid,
        ];
        let found = descendants(&nodes, 10);
        let summary: Vec<(u32, usize, Option<String>)> = found
            .iter()
            .map(|&(index, depth)| (nodes[index].pid, depth, exe(nodes[index].text())))
            .collect();
        assert_eq!(
            summary,
            vec![
                (20, 1, Some("powershell.exe".into())),
                (21, 2, Some("python.exe".into())),
            ]
        );
    }

    #[test]
    fn filters() {
        let first: Vec<u16> = "CONHOST.EXE".encode_utf16().collect();
        let second: Vec<u16> = "OpenConsole.exe".encode_utf16().collect();
        let third: Vec<u16> = "cmd.exe".encode_utf16().collect();
        assert!(console(&first));
        assert!(console(&second));
        assert!(!console(&third));
        assert!(!console(&[0xD800]));
        assert_eq!(exe(&[0xD800]), None);
    }

    #[test]
    fn bounded() {
        let mut nodes = vec![make(1, 0, "cmd.exe")];
        for pid in 2..(CAP as u32 + 32) {
            nodes.push(make(pid, 1, "worker.exe"));
        }
        let found = descendants(&nodes, 1);
        assert_eq!(found.len(), CAP - 1);
    }
}
