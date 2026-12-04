use crate::config::Provider;
use protocol::wire::{
    Fault,
    mount::{BYTES, Location, Origin, Page},
};
use std::{
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub(super) fn query(provider: Provider, origin: Origin, location: Location) -> Result<Page, Fault> {
    let input = serde_json::to_vec(&serde_json::json!({
        "version": 1, "origin": origin, "page": location.page, "cursor": location.cursor,
    }))
    .map_err(|_| fault("request"))?;
    let mut child = Command::new(provider.executable)
        .args(provider.arguments)
        .current_dir("/")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| fault("launch"))?;
    let result = exchange(&mut child, &input);
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn exchange(child: &mut Child, input: &[u8]) -> Result<Page, Fault> {
    let mut writer = child.stdin.take();
    let mut reader = child.stdout.take().ok_or_else(|| fault("pipe"))?;
    let stdin = writer.as_ref().ok_or_else(|| fault("pipe"))?;
    for fd in [
        std::os::fd::AsFd::as_fd(stdin),
        std::os::fd::AsFd::as_fd(&reader),
    ] {
        let flags = rustix::fs::fcntl_getfl(fd).map_err(|_| fault("pipe"))?;
        rustix::fs::fcntl_setfl(fd, flags | rustix::fs::OFlags::NONBLOCK)
            .map_err(|_| fault("pipe"))?;
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut offset = 0;
    let mut output = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        if Instant::now() >= deadline {
            return Err(fault("timeout"));
        }
        if let Some(pipe) = &mut writer {
            offset += transfer(pipe.write(&input[offset..]))?.unwrap_or(0);
            if offset == input.len() {
                writer.take();
            }
        }
        let count = transfer(reader.read(&mut buffer))?;
        if let Some(0) = count
            && let Some(status) = child.try_wait().map_err(|_| fault("exit"))?
        {
            if !status.success() || offset != input.len() {
                return Err(fault("failed"));
            }
            return decode(&output);
        }
        let count = count.unwrap_or(0);
        if output.len() + count > BYTES {
            return Err(fault("oversized page"));
        }
        if count > 0 {
            output.extend_from_slice(&buffer[..count]);
            continue;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn transfer(result: io::Result<usize>) -> Result<Option<usize>, Fault> {
    match result {
        Ok(n) => Ok(Some(n)),
        Err(e) if transient(&e) => Ok(None),
        Err(_) => Err(fault("pipe")),
    }
}

fn decode(output: &[u8]) -> Result<Page, Fault> {
    let page: Page = serde_json::from_slice(output).map_err(|_| fault("invalid page"))?;
    page.valid()
        .then_some(page)
        .ok_or_else(|| fault("invalid page"))
}

fn transient(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

pub(super) fn fault(reason: &str) -> Fault {
    Fault {
        code: "mount.provider".into(),
        message: format!("Provider {reason}"),
    }
}
