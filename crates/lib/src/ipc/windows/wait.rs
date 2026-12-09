use super::handle::Handle;
use std::{ffi::c_void, io, ptr::null_mut, time::Duration};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_FAILED, WAIT_TIMEOUT},
    System::Threading::{
        CreateEventW, INFINITE, RegisterWaitForSingleObject, SetEvent, UnregisterWaitEx,
        WT_EXECUTEONLYONCE, WaitForMultipleObjects, WaitForSingleObject,
    },
};

pub(crate) fn wait(handles: &[HANDLE], timeout: Option<Duration>) -> io::Result<bool> {
    let millis = timeout.map_or(INFINITE, |time| {
        time.as_nanos()
            .div_ceil(1_000_000)
            .min(u128::from(INFINITE - 1)) as u32
    });
    let result = match handles.len() {
        0 => {
            if let Some(timeout) = timeout {
                std::thread::sleep(timeout);
            }
            return Ok(false);
        }
        1..=64 => unsafe {
            WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, millis)
        },
        _ => {
            let event = Handle::new(unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) })?;
            let mut registrations = Registrations(Vec::with_capacity(handles.len()));
            for &handle in handles {
                let mut registration = null_mut();
                if unsafe {
                    RegisterWaitForSingleObject(
                        &mut registration,
                        handle,
                        Some(signal),
                        event.raw(),
                        INFINITE,
                        WT_EXECUTEONLYONCE,
                    )
                } == 0
                {
                    return Err(io::Error::last_os_error());
                }
                registrations.0.push(registration);
            }
            let result = unsafe { WaitForSingleObject(event.raw(), millis) };
            return outcome(result);
        }
    };
    outcome(result)
}

fn outcome(result: u32) -> io::Result<bool> {
    if result == WAIT_FAILED {
        return Err(io::Error::last_os_error());
    }
    Ok(result != WAIT_TIMEOUT)
}

unsafe extern "system" fn signal(event: *mut c_void, _: bool) {
    unsafe {
        SetEvent(event);
    }
}

struct Registrations(Vec<HANDLE>);

impl Drop for Registrations {
    fn drop(&mut self) {
        for &registration in &self.0 {
            unsafe {
                UnregisterWaitEx(registration, INVALID_HANDLE_VALUE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last() {
        let events: Vec<_> = (0..96)
            .map(|_| Handle::new(unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) }).unwrap())
            .collect();
        let handles: Vec<_> = events.iter().map(Handle::raw).collect();
        assert!(!wait(&handles, Some(Duration::ZERO)).unwrap());
        let last = events.last().unwrap().clone().unwrap();
        let signal = std::thread::spawn(move || unsafe { SetEvent(last.raw()) });
        assert!(wait(&handles, Some(Duration::from_secs(2))).unwrap());
        assert_ne!(signal.join().unwrap(), 0);
    }
}
