use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, recvmsg};
use std::{
    fs::{File, Metadata},
    io::{self, IoSliceMut, Read},
    mem::MaybeUninit,
    os::unix::{fs::MetadataExt, net::UnixDatagram},
};

pub(super) fn receive(
    socket: &UnixDatagram,
    child: u32,
    image: &Metadata,
    bytes: &mut [u8],
) -> io::Result<usize> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let message = recvmsg(
        socket,
        &mut [IoSliceMut::new(bytes)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    if message
        .flags
        .intersects(ReturnFlags::CTRUNC | ReturnFlags::TRUNC)
    {
        return Ok(0);
    }
    let sender = control.drain().find_map(|field| match field {
        RecvAncillaryMessage::ScmCredentials(cred) if cred.uid == rustix::process::geteuid() => {
            Some(cred.pid.as_raw_pid())
        }
        _ => None,
    });
    if sender.is_some_and(|pid| owned(pid, child, image).unwrap_or(false)) {
        return Ok(message.bytes);
    }
    Ok(0)
}

fn owned(pid: i32, child: u32, image: &Metadata) -> io::Result<bool> {
    let path = format!("/proc/{pid}");
    let peer = std::fs::metadata(format!("{path}/exe"))?;
    if (image.dev(), image.ino()) != (peer.dev(), peer.ino()) {
        return Ok(false);
    }
    let mut status = Vec::new();
    File::open(format!("{path}/status"))?
        .take(4096)
        .read_to_end(&mut status)?;
    let parent = status.split(|byte| *byte == b'\n').find_map(|line| {
        let value = line.strip_prefix(b"PPid:")?;
        std::str::from_utf8(value).ok()?.trim().parse::<u32>().ok()
    });
    Ok(parent == Some(child))
}
