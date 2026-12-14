use protocol::wire::{Fault, keeper};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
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
        .arg(&stamp);
    let payload = serde_json::to_vec(launch).map_err(native)?;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let mut child = spawn(&mut command, &payload).map_err(native)?;
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    let child = spawn(&command, &dir, &payload).map_err(native)?;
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
fn spawn(command: &mut Command, payload: &[u8]) -> io::Result<std::process::Child> {
    use std::process::Stdio;
    let mut child = command
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(payload)?;
    }
    Ok(child)
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
fn spawn(command: &Command, dir: &Path, payload: &[u8]) -> io::Result<super::windows::Process> {
    use super::windows::{self, Mode};
    use std::os::windows::io::AsHandle;
    use windows_sys::Win32::Foundation::GENERIC_WRITE;

    let (input, writer) = pipe()?;
    let output = windows::null(GENERIC_WRITE)?;
    let child = windows::spawn(
        command,
        dir,
        [input.as_handle(), output.as_handle()],
        Mode::Keeper,
    )?;
    drop((input, output));
    fs::File::from(writer).write_all(payload)?;
    Ok(child)
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
fn pipe() -> io::Result<(
    std::os::windows::io::OwnedHandle,
    std::os::windows::io::OwnedHandle,
)> {
    use std::{
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation},
        System::Pipes::CreatePipe,
    };

    let (mut input, mut writer) = (ptr::null_mut(), ptr::null_mut());
    if unsafe { CreatePipe(&mut input, &mut writer, &super::windows::security(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let (input, writer) = unsafe {
        (
            OwnedHandle::from_raw_handle(input),
            OwnedHandle::from_raw_handle(writer),
        )
    };
    if unsafe { SetHandleInformation(writer.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((input, writer))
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
