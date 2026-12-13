use super::{
    super::{
        handle::{Handle, Security},
        pipe::pair,
    },
    Writer,
};
use crate::{CHUNK, Failure, Stage, Transfer};
use std::{
    io, ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_OPERATION_ABORTED, WAIT_OBJECT_0},
    Storage::FileSystem::ReadFile,
    System::{IO::CancelIoEx, Pipes::PeekNamedPipe, Threading::WaitForSingleObject},
};

fn pipe() -> (Writer, Handle) {
    let (server, peer) = pair(false, 4096, &mut Security::private().unwrap()).unwrap();
    (Writer::new(server).unwrap(), peer)
}

fn available(peer: &Handle) -> u32 {
    let mut count = 0;
    let ok = unsafe {
        PeekNamedPipe(
            peer.raw(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            &mut count,
            ptr::null_mut(),
        )
    };
    assert_ne!(ok, 0, "{}", io::Error::last_os_error());
    count
}

fn drain(peer: &Handle, buffer: &mut [u8]) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut offset = 0;
    while offset < buffer.len() {
        assert!(Instant::now() < deadline);
        let length = available(peer).min((buffer.len() - offset) as u32);
        if length == 0 {
            thread::sleep(Duration::from_millis(1));
            continue;
        }
        let mut count = 0;
        let ok = unsafe {
            ReadFile(
                peer.raw(),
                buffer[offset..].as_mut_ptr(),
                length,
                &mut count,
                ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        assert!((1..=length).contains(&count));
        offset += count as usize;
    }
}

#[test]
fn pending() {
    let (mut writer, peer) = pipe();
    let data = [b'x'; CHUNK];
    assert_eq!(writer.write(&data).unwrap(), Transfer::Pending);
    let event = writer.event().unwrap();
    assert!(!writer.ready());
    assert_eq!(writer.write(&data).unwrap(), Transfer::Pending);

    let mut received = [0; CHUNK];
    drain(&peer, &mut received);
    assert_eq!(unsafe { WaitForSingleObject(event, 5_000) }, WAIT_OBJECT_0);
    assert!(writer.ready());
    assert_eq!(
        writer.write(&data).unwrap(),
        Transfer::Bytes(received.len())
    );
    assert_eq!(received, data);
    assert!(writer.event().is_none());
    assert_eq!(available(&peer), 0);
}

#[test]
fn canceled() {
    let (mut writer, _peer) = pipe();
    let data = [b'x'; CHUNK];
    assert_eq!(writer.write(&data).unwrap(), Transfer::Pending);
    let event = writer.event().unwrap();
    let ok = unsafe { CancelIoEx(writer.handle.raw(), &writer.slot.overlapped) };
    assert_ne!(ok, 0, "{}", io::Error::last_os_error());
    assert_eq!(unsafe { WaitForSingleObject(event, 5_000) }, WAIT_OBJECT_0);
    let Failure::Io { stage, cause } = writer.write(&data).unwrap_err() else {
        panic!("expected write failure");
    };
    assert_eq!(stage, Stage::Write);
    assert_eq!(cause.raw_os_error(), Some(ERROR_OPERATION_ABORTED as i32));
    assert!(writer.event().is_none());
    assert_eq!(writer.write(&data).unwrap(), Transfer::Eof);
}
