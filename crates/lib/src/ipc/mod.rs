#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod channel;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn poll(
    events: &mut [rustix::event::PollFd<'_>],
    timeout: Option<std::time::Duration>,
) -> std::io::Result<bool> {
    let timeout = timeout.map(|time| rustix::time::Timespec {
        tv_sec: time.as_secs().min(i64::MAX as u64) as i64,
        tv_nsec: time.subsec_nanos().into(),
    });
    match rustix::event::poll(events, timeout.as_ref()) {
        Ok(count) => Ok(count != 0),
        Err(rustix::io::Errno::INTR) => Ok(true),
        Err(error) => Err(error.into()),
    }
}
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use channel::Channel;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod connection;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod link;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod service;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) mod socket;
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub(crate) mod windows;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use connection::Connection;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use service::Service;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use socket::private;
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub use windows::{Channel, Connection, Service, private, secure};

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod metrics;

pub fn error(error: protocol::Failure) -> std::io::Error {
    std::io::Error::other(format!("{}: {}", error.code(), error.message()))
}
