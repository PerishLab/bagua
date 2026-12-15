use std::{ffi::c_void, io};
use windows_sys::Win32::Foundation::UNICODE_STRING;

pub(super) const CAP: usize = 256;
pub(super) const WIDE: usize = 260;
const CLASS: i32 = 5;
const MISMATCH: u32 = 0xC000_0004;
const SMALL: u32 = 0xC000_0023;
const LIMIT: usize = 16 * 1024 * 1024;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(
        class: i32,
        info: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> i32;
}

#[repr(C)]
struct Record {
    next: u32,
    _threads: u32,
    _reserved: [u8; 48],
    image: UNICODE_STRING,
    _priority: i32,
    pid: windows_sys::Win32::Foundation::HANDLE,
    parent: *mut c_void,
}

pub(super) struct Node {
    pub pid: u32,
    pub parent: u32,
    pub wide: [u16; WIDE],
    pub length: usize,
}

impl Node {
    pub fn text(&self) -> &[u16] {
        &self.wide[..self.length]
    }
}

pub(super) fn listed() -> io::Result<Vec<Node>> {
    let mut length = 256 * 1024u32;
    loop {
        if length as usize > LIMIT {
            return Err(io::Error::other("process list exceeds its bound"));
        }
        let mut storage = vec![0u8; length as usize];
        let mut needed = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(CLASS, storage.as_mut_ptr().cast(), length, &mut needed)
        };
        if status == 0 {
            storage.truncate(needed.max(length) as usize);
            return parse(&storage);
        }
        if status as u32 != MISMATCH && status as u32 != SMALL {
            return Err(io::Error::from_raw_os_error(status));
        }
        length = needed.max(length.saturating_mul(2));
    }
}

fn parse(bytes: &[u8]) -> io::Result<Vec<Node>> {
    let mut nodes = Vec::new();
    let mut offset = 0usize;
    loop {
        let header = record(bytes, offset)?;
        let pid = header.pid as usize as u32;
        let parent = header.parent as usize as u32;
        if pid != 0 {
            let (wide, length) = image(bytes, header.image);
            nodes.push(Node {
                pid,
                parent,
                wide,
                length,
            });
        }
        if header.next == 0 {
            return Ok(nodes);
        }
        let next = offset
            .checked_add(header.next as usize)
            .ok_or_else(|| io::Error::other("invalid process list"))?;
        if next <= offset || next > bytes.len() {
            return Err(io::Error::other("invalid process list"));
        }
        offset = next;
    }
}

fn record(bytes: &[u8], offset: usize) -> io::Result<&Record> {
    let end = offset
        .checked_add(std::mem::size_of::<Record>())
        .ok_or_else(|| io::Error::other("invalid process list"))?;
    if end > bytes.len() {
        return Err(io::Error::other("invalid process list"));
    }
    Ok(unsafe { &*bytes.as_ptr().add(offset).cast::<Record>() })
}

fn image(bytes: &[u8], value: UNICODE_STRING) -> ([u16; WIDE], usize) {
    let count = value.Length as usize;
    if count == 0 || value.Buffer.is_null() || !count.is_multiple_of(2) {
        return ([0; WIDE], 0);
    }
    let base = bytes.as_ptr() as usize;
    let start = value.Buffer as usize;
    let Some(offset) = start.checked_sub(base) else {
        return ([0; WIDE], 0);
    };
    let Some(end) = offset.checked_add(count) else {
        return ([0; WIDE], 0);
    };
    if end > bytes.len() {
        return ([0; WIDE], 0);
    }
    let units = count / 2;
    let slice = unsafe { std::slice::from_raw_parts(value.Buffer, units) };
    let length = units.min(WIDE);
    let mut wide = [0u16; WIDE];
    wide[..length].copy_from_slice(&slice[..length]);
    (wide, length)
}

#[cfg(test)]
mod tests {
    use super::{Node, Record, WIDE, image, listed, parse};
    use std::mem::size_of;
    use windows_sys::Win32::{Foundation::UNICODE_STRING, System::Threading::GetCurrentProcessId};

    #[test]
    fn present() {
        let pid = unsafe { GetCurrentProcessId() };
        let nodes = listed().unwrap();
        assert!(nodes.iter().any(|node| node.pid == pid));
    }

    #[test]
    fn decoded() {
        let name: Vec<u16> = "cmd.exe".encode_utf16().collect();
        let mut bytes = vec![0u8; size_of::<Record>() + name.len() * 2];
        let value = UNICODE_STRING {
            Length: (name.len() * 2) as u16,
            MaximumLength: (name.len() * 2) as u16,
            Buffer: bytes[size_of::<Record>()..].as_mut_ptr().cast(),
        };
        bytes[size_of::<Record>()..].copy_from_slice(unsafe {
            std::slice::from_raw_parts(name.as_ptr().cast(), name.len() * 2)
        });
        let (wide, length) = image(&bytes, value);
        assert_eq!(&wide[..length], name.as_slice());
        let empty = UNICODE_STRING {
            Length: 2,
            MaximumLength: 2,
            Buffer: std::ptr::null_mut(),
        };
        assert_eq!(image(&bytes, empty).1, 0);
        assert!(parse(&[0u8; 8]).is_err());
    }

    #[test]
    fn node() {
        let node = Node {
            pid: 1,
            parent: 0,
            wide: [0; WIDE],
            length: 0,
        };
        assert!(node.text().is_empty());
    }
}
