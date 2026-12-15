mod proc;
mod query;
mod tree;

use super::handle::Handle;
use crate::Foreground;
use std::io;

pub(super) fn read(id: u32, child: Option<&Handle>) -> io::Result<Foreground> {
    let child = child.ok_or_else(|| io::Error::other("pane process is exited or retiring"))?;
    proc::alive(child.raw())?;
    let root = proc::Target::open(id)?;
    let base = root.stamp()?;
    let (target, image) = tree::select(id, base.started)?;
    let before = target.stamp()?;
    let command = match image
        .as_deref()
        .map(proc::stem)
        .filter(|name| !name.is_empty() && name.len() <= 256)
    {
        Some(name) => name.into(),
        None => target.command()?,
    };
    let cwd = target.cwd()?;
    if target.stamp()? != before || root.stamp()? != base || proc::alive(child.raw()).is_err() {
        return Err(io::Error::other(
            "foreground process changed during observation",
        ));
    }
    Ok(Foreground {
        pid: before.pid,
        session: id,
        started: before.started,
        command,
        cwd,
    })
}
