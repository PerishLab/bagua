use super::handle::Handle;
use std::{ffi::c_void, io, ptr::null_mut, time::Duration};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CREATE_WAITABLE_TIMER_MANUAL_RESET,
        CancelWaitableTimer, CreateEventW, CreateWaitableTimerExW, INFINITE,
        RegisterWaitForSingleObject, SetEvent, SetWaitableTimer, TIMER_ALL_ACCESS,
        UnregisterWaitEx, WT_EXECUTEONLYONCE, WaitForMultipleObjects, WaitForSingleObject,
    },
};

const FINE: Duration = Duration::from_millis(50);

thread_local! {
    static TIMER: Option<Handle> = Handle::new(unsafe {
        CreateWaitableTimerExW(
            null_mut(),
            null_mut(),
            CREATE_WAITABLE_TIMER_MANUAL_RESET | CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS,
        )
    })
    .ok();
}

pub(crate) fn wait(handles: &[HANDLE], timeout: Option<Duration>) -> io::Result<bool> {
    if let Some(duration) = timeout.filter(|time| !time.is_zero() && *time <= FINE)
        && let Some(result) = precise(handles, duration)?
    {
        return Ok(result);
    }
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
            let (event, _registrations) = group(handles)?;
            let result = unsafe { WaitForSingleObject(event.raw(), millis) };
            return outcome(result);
        }
    };
    outcome(result)
}

fn precise(handles: &[HANDLE], timeout: Duration) -> io::Result<Option<bool>> {
    let due = -i64::try_from(timeout.as_nanos().div_ceil(100).max(1)).unwrap_or(i64::MAX);
    TIMER.with(|timer| {
        let Some(timer) = timer.as_ref() else {
            return Ok(None);
        };
        if unsafe { SetWaitableTimer(timer.raw(), &due, 0, None, null_mut(), 0) } == 0 {
            return Ok(None);
        }
        let result = match handles.len() {
            0 => {
                let code = unsafe { WaitForSingleObject(timer.raw(), INFINITE) };
                if code == WAIT_FAILED {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(Some(false))
                }
            }
            1..=63 => {
                let mut all = [null_mut(); 64];
                all[..handles.len()].copy_from_slice(handles);
                all[handles.len()] = timer.raw();
                let code = unsafe {
                    WaitForMultipleObjects((handles.len() + 1) as u32, all.as_ptr(), 0, INFINITE)
                };
                if code == WAIT_FAILED {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(Some(code != WAIT_OBJECT_0 + handles.len() as u32))
                }
            }
            _ => {
                let (event, _registrations) = group(handles)?;
                let pair = [event.raw(), timer.raw()];
                let code = unsafe { WaitForMultipleObjects(2, pair.as_ptr(), 0, INFINITE) };
                if code == WAIT_FAILED {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(Some(code != WAIT_OBJECT_0 + 1))
                }
            }
        };
        unsafe {
            CancelWaitableTimer(timer.raw());
        }
        result
    })
}

fn group(handles: &[HANDLE]) -> io::Result<(Handle, Registrations)> {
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
    Ok((event, registrations))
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
        assert!(!wait(&handles, Some(Duration::from_millis(2))).unwrap());
        let last = events.last().unwrap().clone().unwrap();
        let signal = std::thread::spawn(move || unsafe { SetEvent(last.raw()) });
        assert!(wait(&handles, Some(Duration::from_secs(2))).unwrap());
        assert_ne!(signal.join().unwrap(), 0);
    }

    #[test]
    fn short() {
        let event = Handle::new(unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) }).unwrap();
        assert!(!wait(&[], Some(Duration::from_millis(2))).unwrap());
        assert!(!wait(&[event.raw()], Some(Duration::from_millis(2))).unwrap());
        assert_ne!(unsafe { SetEvent(event.raw()) }, 0);
        assert!(wait(&[event.raw()], Some(Duration::from_millis(10))).unwrap());
    }
}
