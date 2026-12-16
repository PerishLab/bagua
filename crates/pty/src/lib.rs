mod error;
mod io;
mod launch;
mod lifecycle;
mod metrics;
mod size;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux;
#[cfg(not(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
)))]
mod unsupported;
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod windows;

pub use error::{Failure, Stage};
pub use io::{CHUNK, Interest, Readiness, Transfer};
pub use launch::Launch;
pub use lifecycle::{Event, Exit, Foreground, GRACE, Lifecycle, State, Status, Transition};
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use linux::Process;
pub use metrics::{BUCKETS, Counter, Flow, Histogram, Metrics};
pub use size::Size;
#[cfg(not(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
)))]
pub use unsupported::Process;
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub use windows::{Process, normalize};

pub const SUPPORTED: bool = cfg!(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "windows", target_arch = "x86_64")
));
