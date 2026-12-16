use windows_sys::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass, IDLE_PRIORITY_CLASS,
    NORMAL_PRIORITY_CLASS, SetPriorityClass,
};

pub fn normalize() {
    promote(unsafe { GetCurrentProcess() });
}

fn promoted(priority: u32) -> u32 {
    match priority {
        IDLE_PRIORITY_CLASS | BELOW_NORMAL_PRIORITY_CLASS => NORMAL_PRIORITY_CLASS,
        _ => priority,
    }
}

pub(super) fn promote(process: windows_sys::Win32::Foundation::HANDLE) {
    let current = unsafe { GetPriorityClass(process) };
    let priority = promoted(current);
    if priority != current {
        unsafe {
            SetPriorityClass(process, priority);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::{
        ABOVE_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS, REALTIME_PRIORITY_CLASS,
    };

    #[test]
    fn classes() {
        assert_eq!(promoted(IDLE_PRIORITY_CLASS), NORMAL_PRIORITY_CLASS);
        assert_eq!(promoted(BELOW_NORMAL_PRIORITY_CLASS), NORMAL_PRIORITY_CLASS);
        for priority in [
            NORMAL_PRIORITY_CLASS,
            ABOVE_NORMAL_PRIORITY_CLASS,
            HIGH_PRIORITY_CLASS,
            REALTIME_PRIORITY_CLASS,
        ] {
            assert_eq!(promoted(priority), priority);
        }
    }
}
