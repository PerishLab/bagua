use std::{ffi::c_void, io, ptr::null_mut};
use windows_sys::{
    Win32::System::Variant::VARIANT,
    core::{BSTR, HRESULT},
};

type Slot = unsafe extern "system" fn();
pub(super) type Raw = *mut c_void;
type Output = *mut Raw;

#[repr(C)]
struct Base {
    query: Slot,
    retain: Slot,
    release: unsafe extern "system" fn(Raw) -> u32,
}

#[repr(C)]
struct Dispatch {
    unknown: Base,
    count: Slot,
    information: Slot,
    names: Slot,
    invoke: Slot,
}

#[repr(C)]
pub(super) struct Service {
    dispatch: Dispatch,
    pub folder: unsafe extern "system" fn(Raw, BSTR, Output) -> HRESULT,
    running: Slot,
    task: Slot,
    pub connect: unsafe extern "system" fn(Raw, VARIANT, VARIANT, VARIANT, VARIANT) -> HRESULT,
    connected: Slot,
    server: Slot,
    user: Slot,
    domain: Slot,
    version: Slot,
}

#[repr(C)]
pub(super) struct Folder {
    dispatch: Dispatch,
    name: Slot,
    path: Slot,
    folder: Slot,
    folders: Slot,
    create: Slot,
    remove: Slot,
    task: Slot,
    tasks: Slot,
    pub delete: unsafe extern "system" fn(Raw, BSTR, i32) -> HRESULT,
    pub register: unsafe extern "system" fn(
        Raw,
        BSTR,
        BSTR,
        i32,
        VARIANT,
        VARIANT,
        i32,
        VARIANT,
        Output,
    ) -> HRESULT,
    definition: Slot,
    security: Slot,
    secure: Slot,
}

#[repr(C)]
pub(super) struct Registered {
    dispatch: Dispatch,
    name: Slot,
    path: Slot,
    state: Slot,
    enabled: Slot,
    enable: Slot,
    pub run: unsafe extern "system" fn(Raw, VARIANT, Output) -> HRESULT,
    extended: Slot,
    instances: Slot,
    recent: Slot,
    result: Slot,
    missed: Slot,
    next: Slot,
    definition: Slot,
    xml: Slot,
    security: Slot,
    secure: Slot,
    stop: Slot,
    times: Slot,
}

#[repr(C)]
pub(super) struct Running {
    dispatch: Dispatch,
    name: Slot,
    instance: Slot,
    path: Slot,
    state: Slot,
    action: Slot,
    stop: Slot,
    refresh: Slot,
    engine: Slot,
}

pub(super) struct Pointer<T> {
    raw: Raw,
    table: std::marker::PhantomData<T>,
}

impl<T> Pointer<T> {
    pub fn new() -> Self {
        Self {
            raw: null_mut(),
            table: std::marker::PhantomData,
        }
    }

    pub fn out(&mut self) -> Output {
        &mut self.raw
    }

    pub fn raw(&self) -> Raw {
        self.raw
    }

    pub fn table(&self) -> io::Result<&T> {
        if self.raw.is_null() {
            return Err(io::Error::other("Task Scheduler returned no interface"));
        }
        Ok(unsafe { &**self.raw.cast::<*const T>() })
    }
}

impl<T> Drop for Pointer<T> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { ((**self.raw.cast::<*const Base>()).release)(self.raw) };
        }
    }
}
