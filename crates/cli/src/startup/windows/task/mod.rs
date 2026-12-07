mod action;
mod interface;

use interface::{Folder, Pointer, Registered, Running, Service};
use std::{
    io,
    path::Path,
    process::Command,
    ptr::null,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{RPC_E_CHANGED_MODE, SysAllocStringLen, SysFreeString},
        Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            Variant::{VARIANT, VT_BSTR},
        },
    },
    core::{BSTR, GUID, HRESULT},
};

const CLASS: GUID = GUID::from_u128(0x0f87369f_a4e5_4cfc_bd3e_73e6154572dd);
const SERVICE: GUID = GUID::from_u128(0x2faba4c7_4da9_4013_9697_20cc3fd40f85);
const UPDATE: i32 = 6;
const INTERACTIVE: i32 = 3;

struct Apartment(bool);

impl Apartment {
    fn enter() -> io::Result<Self> {
        let result = unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED as u32) };
        if result != RPC_E_CHANGED_MODE {
            check(result, "initialize COM")?;
        }
        Ok(Self(result >= 0))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

struct Text(BSTR);

impl Text {
    fn new(value: &str) -> io::Result<Self> {
        let wide: Vec<_> = value.encode_utf16().collect();
        let length = u32::try_from(wide.len()).map_err(io::Error::other)?;
        let value = unsafe { SysAllocStringLen(wide.as_ptr(), length) };
        if value.is_null() {
            return Err(io::Error::other("Task Scheduler string allocation failed"));
        }
        Ok(Self(value))
    }

    fn variant(&self) -> VARIANT {
        let mut variant = VARIANT::default();
        variant.Anonymous.Anonymous.vt = VT_BSTR;
        variant.Anonymous.Anonymous.Anonymous.bstrVal = self.0;
        variant
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        unsafe { SysFreeString(self.0) };
    }
}

pub(super) fn activate(command: &Command, path: &Path, account: &str) -> io::Result<Instant> {
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("socket has no parent"))?;
    let xml = Text::new(&action::xml(command, directory)?)?;
    let name = Text::new(&name(path)?)?;
    let account = Text::new(account)?;
    let apartment = Apartment::enter()?;
    let folder = root()?;
    let task = register(&folder, &name, &xml, &account)?;
    let ready = run(&task).and_then(|()| wait(path));
    let result = unsafe { (folder.table()?.delete)(folder.raw(), name.0, 0) };
    let deleted = check(result, "delete transient task");
    drop(task);
    drop(folder);
    drop(apartment);
    ready.and_then(|deadline| deleted.map(|()| deadline))
}

fn wait(path: &Path) -> io::Result<Instant> {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !path.try_exists()? && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(deadline)
}

fn root() -> io::Result<Pointer<Folder>> {
    let mut service = Pointer::<Service>::new();
    let result = unsafe {
        CoCreateInstance(
            &CLASS,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &SERVICE,
            service.out(),
        )
    };
    check(result, "create service")?;
    let table = service.table()?;
    let empty = VARIANT::default();
    let result = unsafe { (table.connect)(service.raw(), empty, empty, empty, empty) };
    check(result, "connect to service")?;
    let mut folder = Pointer::<Folder>::new();
    let root = Text::new("\\")?;
    let result = unsafe { (table.folder)(service.raw(), root.0, folder.out()) };
    check(result, "open root folder")?;
    Ok(folder)
}

fn register(
    folder: &Pointer<Folder>,
    name: &Text,
    xml: &Text,
    account: &Text,
) -> io::Result<Pointer<Registered>> {
    let mut task = Pointer::<Registered>::new();
    let empty = VARIANT::default();
    let result = unsafe {
        (folder.table()?.register)(
            folder.raw(),
            name.0,
            xml.0,
            UPDATE,
            account.variant(),
            empty,
            INTERACTIVE,
            empty,
            task.out(),
        )
    };
    check(result, "register interactive task")?;
    Ok(task)
}

fn run(task: &Pointer<Registered>) -> io::Result<()> {
    let mut running = Pointer::<Running>::new();
    let result = unsafe { (task.table()?.run)(task.raw(), VARIANT::default(), running.out()) };
    check(result, "run interactive task")
}

fn check(result: HRESULT, action: &str) -> io::Result<()> {
    if result < 0 {
        return Err(io::Error::other(format!(
            "Task Scheduler could not {action} (HRESULT {:#010x})",
            result as u32
        )));
    }
    Ok(())
}

fn name(path: &Path) -> io::Result<String> {
    let path = path
        .to_str()
        .ok_or_else(|| io::Error::other("socket path must be UTF-8"))?;
    let length = u32::try_from(path.len()).map_err(io::Error::other)?;
    let mut digest = [0; 32];
    let result = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            path.as_ptr(),
            length,
            digest.as_mut_ptr(),
            32,
        )
    };
    if result < 0 {
        return Err(io::Error::other("Task Scheduler socket hashing failed"));
    }
    let prefix = u64::from_be_bytes(digest[..8].try_into().unwrap());
    Ok(format!("BaguaHostActivate-{prefix:016x}"))
}
