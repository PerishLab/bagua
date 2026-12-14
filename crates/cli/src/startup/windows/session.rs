use super::account::{Account, decode};
use std::{io, mem::size_of_val, ptr::null_mut, slice};
use windows_sys::Win32::{
    Globalization::{CSTR_EQUAL, CompareStringOrdinal},
    System::{
        JobObjects::{
            IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, QueryInformationJobObject,
        },
        RemoteDesktop::{
            ProcessIdToSessionId, WTS_CONNECTSTATE_CLASS, WTS_CURRENT_SERVER_HANDLE,
            WTS_INFO_CLASS, WTS_SESSION_INFOW, WTSActive, WTSConnectState, WTSDisconnected,
            WTSDomainName, WTSEnumerateSessionsW, WTSFreeMemory, WTSQuerySessionInformationW,
            WTSUserName,
        },
        Threading::{GetCurrentProcess, GetCurrentProcessId},
    },
};

pub(super) struct Session {
    number: u32,
    state: WTS_CONNECTSTATE_CLASS,
    account: Account,
}

struct Memory<T>(*mut T);

impl<T> Drop for Memory<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WTSFreeMemory(self.0.cast()) };
        }
    }
}

impl<T> Memory<T> {
    fn slice(&self, count: usize) -> io::Result<&[T]> {
        if count == 0 {
            return Ok(&[]);
        }
        if self.0.is_null() {
            return Err(io::Error::other("Windows session query returned no data"));
        }
        Ok(unsafe { slice::from_raw_parts(self.0, count) })
    }
}

pub(super) fn current() -> io::Result<u32> {
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(session)
}

pub(super) fn scheduled(account: &Account, sessions: Vec<Session>) -> bool {
    sessions
        .iter()
        .any(|session| eligible(session.number, session.state) && session.matches(account))
}

pub(super) fn permits() -> io::Result<bool> {
    let mut inside = 0;
    if unsafe { IsProcessInJob(GetCurrentProcess(), null_mut(), &mut inside) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if inside == 0 {
        return Ok(true);
    }
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    let mut bytes = 0;
    if unsafe {
        QueryInformationJobObject(
            null_mut(),
            JobObjectExtendedLimitInformation,
            (&raw mut limits).cast(),
            size_of_val(&limits) as u32,
            &mut bytes,
        )
    } == 0
    {
        return Ok(false);
    }
    Ok(limits.BasicLimitInformation.LimitFlags & JOB_OBJECT_LIMIT_BREAKAWAY_OK != 0)
}

impl Session {
    fn matches(&self, account: &Account) -> bool {
        !self.account.user.is_empty()
            && equal(&self.account.user, &account.user)
            && equal(&self.account.domain, &account.domain)
    }
}

fn eligible(number: u32, state: WTS_CONNECTSTATE_CLASS) -> bool {
    number != 0 && (state == WTSActive || state == WTSDisconnected)
}

fn equal(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    let left: Vec<_> = left.encode_utf16().collect();
    let right: Vec<_> = right.encode_utf16().collect();
    let order = unsafe {
        CompareStringOrdinal(
            left.as_ptr(),
            left.len() as i32,
            right.as_ptr(),
            right.len() as i32,
            1,
        )
    };
    order == CSTR_EQUAL
}

pub(super) fn list() -> io::Result<Vec<Session>> {
    let mut data = Memory::<WTS_SESSION_INFOW>(null_mut());
    let mut count = 0;
    let result =
        unsafe { WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut data.0, &mut count) };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(data
        .slice(count as usize)?
        .iter()
        .filter(|item| eligible(item.SessionId, item.State))
        .filter_map(|item| Station(item.SessionId).read().ok())
        .collect())
}

struct Station(u32);

impl Station {
    fn read(&self) -> io::Result<Session> {
        let (data, bytes) = self.query(WTSConnectState)?;
        if bytes as usize != size_of::<WTS_CONNECTSTATE_CLASS>() || data.0.is_null() {
            return Err(io::Error::other(
                "Windows session query returned an invalid state",
            ));
        }
        let state = unsafe { data.0.cast::<WTS_CONNECTSTATE_CLASS>().read_unaligned() };
        Ok(Session {
            number: self.0,
            state,
            account: Account {
                user: self.text(WTSUserName)?,
                domain: self.text(WTSDomainName)?,
            },
        })
    }

    fn text(&self, class: WTS_INFO_CLASS) -> io::Result<String> {
        let (data, bytes) = self.query(class)?;
        decode(data.slice(bytes as usize / size_of::<u16>())?)
    }

    fn query(&self, class: WTS_INFO_CLASS) -> io::Result<(Memory<u16>, u32)> {
        let mut data = Memory(null_mut());
        let mut bytes = 0;
        let result = unsafe {
            WTSQuerySessionInformationW(
                WTS_CURRENT_SERVER_HANDLE,
                self.0,
                class,
                &mut data.0,
                &mut bytes,
            )
        };
        if result == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((data, bytes))
    }
}

#[cfg(test)]
mod checks {
    use super::*;
    use windows_sys::Win32::System::RemoteDesktop::WTSConnected;

    fn account(domain: &str, user: &str) -> Account {
        Account {
            domain: domain.into(),
            user: user.into(),
        }
    }

    #[test]
    fn selection() {
        let caller = account("Local", "Élodie");
        let session = |number, state, domain, user| Session {
            number,
            state,
            account: account(domain, user),
        };
        assert!(scheduled(
            &caller,
            vec![session(1, WTSActive, "Local", "Élodie")]
        ));
        assert!(!scheduled(&caller, Vec::new()));
        assert!(!scheduled(
            &caller,
            vec![
                session(0, WTSActive, "Local", "Élodie"),
                session(1, WTSConnected, "Local", "Élodie"),
                session(2, WTSActive, "Other", "Élodie"),
                session(3, WTSActive, "Local", "Other"),
            ]
        ));
        assert!(scheduled(
            &caller,
            vec![session(2, WTSActive, "LOCAL", "élodie")]
        ));
        assert!(scheduled(
            &caller,
            vec![session(3, WTSDisconnected, "local", "ÉLODIE")]
        ));
    }
}
