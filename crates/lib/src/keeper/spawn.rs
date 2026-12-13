use protocol::wire::{Fault, keeper};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use workspace::Id;

pub(super) struct Started {
    pub path: PathBuf,
    pub instance: [u8; 16],
    pub exit: std::sync::mpsc::Receiver<()>,
}

pub(super) fn start(
    executable: &Path,
    socket: &Path,
    pane: Id,
    launch: &keeper::Launch,
) -> Result<Started, Fault> {
    let dir = directory(socket).map_err(native)?;
    let instance = nonce();
    let path = dir.join(format!("pane-{}-{}.sock", pane.value(), hex(&instance)));
    let stamp = format!(
        "v={};p={};i={}",
        keeper::VERSION,
        pane.value(),
        hex(&instance)
    );
    let mut command = Command::new(executable);
    command
        .arg("keeper")
        .arg("--socket")
        .arg(&path)
        .arg("--pane")
        .arg(pane.value().to_string())
        .arg("--stamp")
        .arg(&stamp)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure(&mut command, &dir);
    let mut child = command.spawn().map_err(native)?;
    let payload = serde_json::to_vec(launch).map_err(native)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&payload).map_err(native)?;
    }
    let (notify, exit) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("bagua-keeper-reap".into())
        .spawn(move || {
            if child.wait().is_ok() {
                let _ = notify.send(());
            }
        });
    Ok(Started {
        path,
        instance,
        exit,
    })
}

fn directory(socket: &Path) -> io::Result<PathBuf> {
    let parent = socket
        .parent()
        .ok_or_else(|| io::Error::other("socket has no parent"))?;
    let dir = parent.join("keepers");
    fs::create_dir_all(&dir)?;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    crate::ipc::secure(&dir)?;
    fs::canonicalize(&dir)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn configure(command: &mut Command, dir: &Path) {
    let _ = dir;
    command.current_dir("/");
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
fn configure(command: &mut Command, dir: &Path) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{
        CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, DETACHED_PROCESS,
    };
    command
        .current_dir(dir)
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

fn nonce() -> [u8; 16] {
    use std::{
        collections::hash_map::RandomState,
        hash::{BuildHasher, Hasher},
    };
    let mut bytes = [0u8; 16];
    let first = RandomState::new().build_hasher().finish().to_ne_bytes();
    let second = RandomState::new().build_hasher().finish().to_ne_bytes();
    bytes[..8].copy_from_slice(&first);
    bytes[8..].copy_from_slice(&second);
    bytes
}

fn hex(bytes: &[u8; 16]) -> String {
    let mut out = String::with_capacity(32);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub(super) fn native(error: impl std::fmt::Display) -> Fault {
    Fault {
        code: "keeper.io".into(),
        message: error.to_string(),
    }
}
