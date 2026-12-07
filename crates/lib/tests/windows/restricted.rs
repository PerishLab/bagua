use super::{Running, directory};
use bagua::ipc::{Connection, Service};
use protocol::wire::{FRAME, Message};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs::{self, File},
    io::{self, Read},
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_NOT_ALL_ASSIGNED, ERROR_SUCCESS, GENERIC_READ, GENERIC_WRITE,
        GetLastError, HANDLE, INVALID_HANDLE_VALUE, LUID, LocalFree,
    },
    Security::{
        ACE_HEADER, ACL, AdjustTokenPrivileges,
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetNamedSecurityInfoW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
            SE_KERNEL_OBJECT, SetSecurityInfo,
        },
        DACL_SECURITY_INFORMATION, GetAce, GetSecurityDescriptorControl, GetSecurityDescriptorDacl,
        LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, OWNER_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSID, SE_DACL_PROTECTED, SE_DEBUG_NAME,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
        UNPROTECTED_DACL_SECURITY_INFORMATION,
    },
    Storage::FileSystem::{
        CreateFileW, OPEN_EXISTING, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
    },
    System::{
        Pipes::PeekNamedPipe,
        Threading::{
            GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
        },
    },
};

pub(super) fn exercise() {
    let _privilege = Privilege::disable();
    let directory = directory();
    let parent = fs::canonicalize(directory.path()).unwrap();
    let first = parent.join("first.sock");
    let second = parent.join("second.sock");
    let _restore = Restore(snapshot());
    let _initial = Running::start(Service::bind(&first).unwrap());
    protect(system().dacl(), PROTECTED_DACL_SECURITY_INFORMATION);
    let restricted = snapshot();
    denied(PROCESS_QUERY_LIMITED_INFORMATION);
    let mut pipe = direct(&first, &owner(&parent));
    assert!(matches!(hello(&mut pipe), Message::Hello { .. }));
    denied(PROCESS_QUERY_LIMITED_INFORMATION);
    let _replacement = Running::start(Service::bind(&second).unwrap());
    let merged = snapshot();
    let access = merged.dacl();
    assert!(!access.is_null());
    assert_eq!(unsafe { (*access).AceCount }, 2);
    assert!((0..2).any(|index| merged.ace(index) == restricted.ace(0)));
    drop(process(PROCESS_QUERY_LIMITED_INFORMATION).unwrap());
    denied(PROCESS_SET_INFORMATION);
    let mut peer = Connection::connect(&second).unwrap();
    assert!(matches!(peer.receive().unwrap(), Message::Hello { .. }));
}

struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

impl Local {
    fn dacl(&self) -> *mut ACL {
        let mut present = 0;
        let mut defaulted = 0;
        let mut dacl = ptr::null_mut();
        let found =
            unsafe { GetSecurityDescriptorDacl(self.0, &mut present, &mut dacl, &mut defaulted) };
        assert_ne!(found, 0);
        dacl
    }

    fn ace(&self, index: u32) -> &[u8] {
        let mut raw = ptr::null_mut();
        assert_ne!(unsafe { GetAce(self.dacl(), index, &mut raw) }, 0);
        let length = unsafe { (*raw.cast::<ACE_HEADER>()).AceSize } as usize;
        unsafe { std::slice::from_raw_parts(raw.cast(), length) }
    }

    fn protection(&self) -> u32 {
        let mut control = 0;
        let mut revision = 0;
        let found = unsafe { GetSecurityDescriptorControl(self.0, &mut control, &mut revision) };
        assert_ne!(found, 0);
        if control & SE_DACL_PROTECTED != 0 {
            return PROTECTED_DACL_SECURITY_INFORMATION;
        }
        UNPROTECTED_DACL_SECURITY_INFORMATION
    }
}

struct Restore(Local);

impl Drop for Restore {
    fn drop(&mut self) {
        protect(self.0.dacl(), self.0.protection());
    }
}

struct Privilege(OwnedHandle, TOKEN_PRIVILEGES);

impl Privilege {
    fn disable() -> Self {
        let mut raw = ptr::null_mut();
        let access = TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY;
        assert_ne!(
            unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut raw) },
            0
        );
        let token = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut identifier = LUID::default();
        assert_ne!(
            unsafe { LookupPrivilegeValueW(ptr::null(), SE_DEBUG_NAME, &mut identifier) },
            0
        );
        let state = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: identifier,
                Attributes: 0,
            }],
        };
        let mut previous = TOKEN_PRIVILEGES::default();
        let mut length = 0;
        let found = unsafe {
            AdjustTokenPrivileges(
                token.as_raw_handle(),
                0,
                &state,
                size_of::<TOKEN_PRIVILEGES>() as u32,
                &mut previous,
                &mut length,
            )
        };
        let status = unsafe { GetLastError() };
        assert!(found != 0 && matches!(status, ERROR_SUCCESS | ERROR_NOT_ALL_ASSIGNED));
        Self(token, previous)
    }
}

impl Drop for Privilege {
    fn drop(&mut self) {
        let found = unsafe {
            AdjustTokenPrivileges(
                self.0.as_raw_handle(),
                0,
                &self.1,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        assert_ne!(found, 0);
    }
}

fn snapshot() -> Local {
    let mut descriptor = ptr::null_mut();
    let status = unsafe {
        GetSecurityInfo(
            GetCurrentProcess(),
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    assert_eq!(status, ERROR_SUCCESS);
    Local(descriptor)
}

fn owner(path: &Path) -> String {
    let target: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor = ptr::null_mut();
    let mut owner = ptr::null_mut();
    let status = unsafe {
        GetNamedSecurityInfoW(
            target.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    assert_eq!(status, ERROR_SUCCESS);
    let _guard = Local(descriptor);
    name(owner)
}

fn system() -> Local {
    let text: Vec<u16> = "D:P(A;;GA;;;SY)\0".encode_utf16().collect();
    let mut descriptor = ptr::null_mut();
    let found = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    };
    assert_ne!(found, 0);
    Local(descriptor)
}

fn protect(dacl: *mut ACL, flags: u32) {
    let status = unsafe {
        SetSecurityInfo(
            GetCurrentProcess(),
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION | flags,
            ptr::null_mut(),
            ptr::null_mut(),
            dacl,
            ptr::null_mut(),
        )
    };
    assert_eq!(status, ERROR_SUCCESS);
}

fn denied(access: u32) {
    assert_eq!(
        process(access).unwrap_err().raw_os_error(),
        Some(ERROR_ACCESS_DENIED as i32)
    );
}

fn process(access: u32) -> io::Result<OwnedHandle> {
    let handle = unsafe { OpenProcess(access, 0, GetCurrentProcessId()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn name(owner: PSID) -> String {
    let mut text = ptr::null_mut();
    assert_ne!(unsafe { ConvertSidToStringSidW(owner, &mut text) }, 0);
    let _guard = Local(text.cast());
    let mut length = 0;
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    String::from_utf16(unsafe { std::slice::from_raw_parts(text, length) }).unwrap()
}

fn direct(path: &Path, owner: &str) -> File {
    let text = path.to_str().unwrap();
    let normalized = text.strip_prefix(r"\\?\").unwrap_or(text).to_lowercase();
    let mut digest = Sha256::new();
    digest.update(owner.as_bytes());
    digest.update([0]);
    digest.update(normalized.as_bytes());
    let target: Vec<u16> = format!(r"\\.\pipe\bagua-v1-{:x}", digest.finalize())
        .encode_utf16()
        .chain([0])
        .collect();
    let handle = unsafe {
        CreateFileW(
            target.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            ptr::null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            ptr::null_mut(),
        )
    };
    assert_ne!(
        handle,
        INVALID_HANDLE_VALUE,
        "{}",
        io::Error::last_os_error()
    );
    unsafe { File::from_raw_handle(handle) }
}

fn hello(pipe: &mut File) -> Message {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut header = [0; 4];
    wait(pipe.as_raw_handle(), header.len(), deadline);
    pipe.read_exact(&mut header).unwrap();
    let length = u32::from_be_bytes(header) as usize;
    assert!((1..=FRAME).contains(&length));
    let mut bytes = vec![0; length];
    wait(pipe.as_raw_handle(), length, deadline);
    pipe.read_exact(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn wait(pipe: HANDLE, length: usize, deadline: Instant) {
    loop {
        let mut available = 0;
        let found = unsafe {
            PeekNamedPipe(
                pipe,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                &mut available,
                ptr::null_mut(),
            )
        };
        assert_ne!(found, 0, "{}", io::Error::last_os_error());
        if available as usize >= length {
            return;
        }
        assert!(Instant::now() < deadline, "missing pipe frame");
        thread::sleep(Duration::from_millis(2));
    }
}
