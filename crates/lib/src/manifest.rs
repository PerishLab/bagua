use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use workspace::Manifest;

pub(crate) const TTL: u64 = 60;

pub(crate) fn path(socket: &Path) -> PathBuf {
    socket.with_file_name("manifest.json")
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn save(socket: &Path, manifest: &Manifest) -> io::Result<()> {
    let target = path(socket);
    reject(&target)?;
    let temp = socket.with_file_name("manifest.tmp");
    reject(&temp)?;
    let body = serde_json::to_vec(manifest).map_err(|e| io::Error::other(e.to_string()))?;
    let mut file = open(&temp)?;
    file.write_all(&body)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, &target)?;
    Ok(())
}

pub(crate) fn take(socket: &Path, current: u64) -> io::Result<Option<Manifest>> {
    let target = path(socket);
    let meta = match fs::symlink_metadata(&target) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "manifest path is not a regular file",
        ));
    }
    #[cfg(unix)]
    secure(&meta)?;
    let raw = fs::read(&target)?;
    let _ = fs::remove_file(&target);
    let manifest: Manifest = serde_json::from_slice(&raw)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    manifest
        .validate(current)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.message()))?;
    Ok(Some(manifest))
}

fn reject(file: &Path) -> io::Result<()> {
    match fs::symlink_metadata(file) {
        Ok(meta) if meta.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing symlink manifest path",
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
fn open(file: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(file)
}

#[cfg(not(unix))]
fn open(file: &Path) -> io::Result<fs::File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(file)
}

#[cfg(unix)]
fn secure(meta: &fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let uid = rustix::process::geteuid().as_raw();
    if meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "manifest ownership or permissions are unsafe",
        ));
    }
    Ok(())
}
