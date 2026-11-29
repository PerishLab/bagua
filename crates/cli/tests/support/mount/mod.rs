mod scopes;
use super::interactive::{Fixture, Peer};
use pty::Size;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, Instant},
};

const PROVIDER: &str = r#"import json, sys, time
from pathlib import Path
q = json.load(sys.stdin)
origin = q['origin']
assert q['version'] == 1 and origin['runtime'] == 'codex' and origin['namespace'] == 'lab'
s = origin['session']
p = q['page']
cursor = q.get('cursor')
page = dict(version=1, summary='Summary ' + s, title='Groups ' + s, rows=[], next=None)
if s == 'offline':
    time.sleep(10)
if p == 'root':
    assert cursor in (None, s+'-more')
    item = s + ('-one' if cursor is None else '-two')
    page.update(rows=[dict(id=item,text=item,page=item)], next=s+'-more' if cursor is None else None)
elif p in (s+'-one', s+'-two'):
    page.update(title='Group detail',rows=[dict(id='post',text='Post #7',page=s+'-post')])
elif p == s+'-post':
    page.update(title='Post #7',rows=[dict(id='body',text='Original text '+s+'\x1b]52;c;unsafe\x07')])
elif p == 'late':
    Path(sys.argv[1]).touch()
    while not Path(sys.argv[1]).with_name("release").exists():
        time.sleep(0.01)
elif p == 'timeout':
    time.sleep(10)
elif p == 'oversize':
    page['title'] = 'x'*65536
elif p == 'many':
    page['rows'] = [dict(id=str(i),text='many') for i in range(33)]
else:
    sys.exit(2)
print(json.dumps(page))"#;

const APPLICATION: &str = r#"import os, select, sys, tty
tty.setraw(0)
while True:
    size = os.get_terminal_size()
    if select.select([0], [], [], 0.04)[0]:
        open(sys.argv[1], 'ab').write(os.read(0, 100))
    with open(sys.argv[2], 'a') as f:
        print(size.columns,size.lines,file=f)
    os.write(1,b'\rLIVE APP')
"#;

struct Lane {
    fixture: Fixture,
    root: tempfile::TempDir,
    config: PathBuf,
    instance: String,
}

impl Lane {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let fixture = Fixture::cold();
        let config = root.path().join("bagua.toml");
        let args = |values: &[&str]| serde_json::to_string(values).unwrap();
        let provider = args(&[
            "-c",
            PROVIDER,
            root.path().join("started").to_str().unwrap(),
        ]);
        let program = args(&[
            "-c",
            APPLICATION,
            root.path().join("input").to_str().unwrap(),
            root.path().join("sizes").to_str().unwrap(),
        ]);
        fs::write(&config, format!("[host.providers.lab]\nexecutable='/usr/bin/python3'\nargs={provider}\n[header]\nenabled=true\ncomponents=['pane']\n[status]\ncomponents=['session','windows','notice']\n[program]\nexecutable='/usr/bin/python3'\nargs={program}\ncwd='/'\nenvironment={{}}\n")).unwrap();
        let mut first = Peer::ordinary(
            &fixture,
            &["--config", config.to_str().unwrap(), "enter", "mount"],
            size(),
        );
        first.until("LIVE APP");
        first.detach();
        let result = cli(&fixture.path(), &["status"]);
        let state = String::from_utf8(result.stdout)
            .unwrap()
            .lines()
            .find_map(|line| {
                let message: serde_json::Value = serde_json::from_str(line).unwrap();
                message.pointer("/Status/state/instance").cloned()
            })
            .unwrap();
        Self {
            fixture,
            root,
            config,
            instance: state.to_string(),
        }
    }

    fn peer(&self, take: bool) -> Peer {
        let mut args = vec!["--config", self.config.to_str().unwrap(), "connect", "1"];
        if take {
            args.push("--take");
        }
        Peer::new(&self.fixture, &args, size())
    }
    fn command(&self, role: &str, args: &[&str]) -> Output {
        let mut argv = vec![role, "1", "mount", "3", "--instance", &self.instance];
        argv.extend_from_slice(args);
        cli(&self.fixture.path(), &argv)
    }
    fn bind(&self, generation: &str, session: &str) {
        let result = self.command(
            "--control",
            &["bind", generation, "lab", "codex", "lab", session],
        );
        assert!(result.status.success(), "{:?}", result);
    }
}

fn cli(path: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bagua"))
        .args(["--no-config", "--json", "--socket"])
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}

fn size() -> Size {
    Size::new(100, 24).unwrap()
}

#[test]
fn navigation() {
    let lane = Lane::new();
    lane.bind("0", "A");
    let mut owner = lane.peer(true);
    let mut observer = lane.peer(false);
    owner.until("Summary A");
    observer.until("confirmed");
    let log = lane.root.path().join("sizes");
    let before = fs::read_to_string(&log).unwrap();
    owner.send(b"\x1b[<0;2;1M\x1b[<0;2;1m");
    owner.until("Groups A");
    owner.send(b"\x1b[6~");
    owner.until("A-two");
    owner.send(b"\r");
    owner.until("Group detail");
    owner.send(b"\r");
    owner.until("Original text A");
    assert!(!owner.output.windows(5).any(|b| b == b"\x1b]52;"));
    observer.until("LIVE APP");
    observer.send(b"\x07m");
    observer.until("A-one");
    owner.send(b"\x7f");
    owner.until("Group detail");
    owner.send(b"\x7f");
    owner.until("A-two");
    owner.send(b"\x1b[5~");
    owner.until("A-one");
    owner.send(b"\x1b[200~ignored paste\x1b[201~\x1b");
    owner.until("LIVE APP");
    assert!(observer.text().contains("Groups A"));
    let after = fs::read_to_string(&log).unwrap();
    assert!(after.len() > before.len());
    let geometry = before.lines().last().unwrap();
    assert!(after[before.len()..].lines().all(|line| line == geometry));
    assert!(!lane.root.path().join("input").exists());
    observer.send(b"\x1b");
    observer.until("LIVE APP");
    observer.detach();
    owner.detach();
}
