use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::ERROR_INSUFFICIENT_BUFFER,
    Security::{GetTokenInformation, LookupAccountSidW, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

pub(super) struct Account {
    pub domain: String,
    pub user: String,
}

impl Account {
    pub fn qualified(&self) -> String {
        if self.domain.is_empty() {
            return self.user.clone();
        }
        format!("{}\\{}", self.domain, self.user)
    }
}

pub(super) fn current() -> io::Result<Account> {
    let mut raw = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let raw = token.as_raw_handle();
    let mut bytes = 0;
    unsafe { GetTokenInformation(raw, TokenUser, null_mut(), 0, &mut bytes) };
    sizing()?;
    let mut data = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
    if unsafe { GetTokenInformation(raw, TokenUser, data.as_mut_ptr().cast(), bytes, &mut bytes) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    let user = unsafe { &*data.as_ptr().cast::<TOKEN_USER>() };
    lookup(user.User.Sid)
}

fn sizing() -> io::Result<()> {
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_INSUFFICIENT_BUFFER as i32) {
        Ok(())
    } else {
        Err(error)
    }
}

fn lookup(sid: PSID) -> io::Result<Account> {
    let (mut users, mut domains, mut usage) = (0, 0, 0);
    unsafe {
        LookupAccountSidW(
            null(),
            sid,
            null_mut(),
            &mut users,
            null_mut(),
            &mut domains,
            &mut usage,
        )
    };
    sizing()?;
    let mut user = vec![0; users as usize];
    let mut domain = vec![0; domains as usize];
    let status = unsafe {
        LookupAccountSidW(
            null(),
            sid,
            user.as_mut_ptr(),
            &mut users,
            domain.as_mut_ptr(),
            &mut domains,
            &mut usage,
        )
    };
    if status == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Account {
        domain: decode(&domain)?,
        user: decode(&user)?,
    })
}

pub(super) fn decode(data: &[u16]) -> io::Result<String> {
    let end = data
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(data.len());
    String::from_utf16(&data[..end]).map_err(io::Error::other)
}
