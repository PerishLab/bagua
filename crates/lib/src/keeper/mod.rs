mod client;
mod codec;
mod ring;
mod server;
mod spawn;

pub(crate) use client::{Client, launch};
pub use server::serve;

use protocol::wire::{Fault, Foreground, keeper};
use pty::{Exit, Process, Size, Status, Transfer};

pub(crate) enum Runner {
    Direct(Process),
    Kept(Client),
}

impl Runner {
    pub fn record(&self) -> Option<workspace::Keeper> {
        match self {
            Self::Direct(_) => None,
            Self::Kept(client) => Some(client.record()),
        }
    }

    pub fn status(&self) -> Status {
        match self {
            Self::Direct(process) => process.status(),
            Self::Kept(client) => client.status(),
        }
    }

    pub fn read(&mut self, buf: &mut [u8]) -> Result<Transfer, Fault> {
        match self {
            Self::Direct(process) => process.read(buf).map_err(fault),
            Self::Kept(client) => client.read(buf),
        }
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<Transfer, Fault> {
        match self {
            Self::Direct(process) => process.write(bytes).map_err(fault),
            Self::Kept(client) => client.write(bytes),
        }
    }

    pub fn resize(&mut self, size: Size) -> Result<(), Fault> {
        match self {
            Self::Direct(process) => process.resize(size).map_err(fault),
            Self::Kept(client) => client.resize(size),
        }
    }

    pub fn retire(&mut self) -> Result<(), Fault> {
        match self {
            Self::Direct(process) => process.retire().map_err(fault),
            Self::Kept(client) => client.retire(),
        }
    }

    pub fn observe(&mut self) -> Result<Option<Exit>, Fault> {
        match self {
            Self::Direct(process) => process.observe().map_err(fault),
            Self::Kept(client) => client.observe(),
        }
    }

    pub fn context(&mut self) -> Result<Foreground, Fault> {
        match self {
            Self::Direct(process) => {
                crate::host::foreground::translate(process.context().map_err(fault)?)
            }
            Self::Kept(client) => client.context(),
        }
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn readable(&self) -> bool {
        match self {
            Self::Direct(process) => process.readable(),
            Self::Kept(client) => client.readable(),
        }
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn writable(&self) -> bool {
        match self {
            Self::Direct(process) => process.writable(),
            Self::Kept(client) => client.writable(),
        }
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    pub fn events(&self, target: &mut Vec<*mut std::ffi::c_void>, writing: bool) {
        match self {
            Self::Direct(process) => process.events(target, writing),
            Self::Kept(client) => client.events(target),
        }
    }
}

pub fn parse(stamp: &str) -> Option<[u8; 16]> {
    let hex = stamp.split(';').find_map(|part| part.strip_prefix("i="))?;
    if hex.len() != 32 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (index, slot) in bytes.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

pub fn prepare(spec: keeper::Launch) -> Option<pty::Launch> {
    let size = Size::new(spec.columns, spec.rows)?;
    let environment: Vec<_> = spec
        .program
        .environment
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
    let mut launch = pty::Launch::new(
        spec.program.executable.into(),
        spec.program.cwd.into(),
        radicula_process::Environment::new(environment),
        size,
    );
    launch.arguments = spec.program.arguments.into_iter().map(Into::into).collect();
    Some(launch)
}

fn fault(error: pty::Failure) -> Fault {
    crate::host::effects::fault(error)
}
