#[cfg(test)]
mod checks;
mod signal;

use super::{ENTER, Frame, LEAVE, Metrics, output::Output};
use rustix::fs::{Mode, OFlags};
use signal::Resize;
use std::{
    fs::File,
    io::{self, IsTerminal, Read, Write},
    os::fd::{AsFd, BorrowedFd},
    time::{Duration, Instant},
};

pub struct Terminal {
    file: File,
    output: Output,
    resize: Resize,
    active: bool,
}

impl Terminal {
    pub fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        match self.file.read(buffer) {
            Ok(0) => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "terminal input closed",
            )),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(0)
            }
            other => other,
        }
    }
    pub fn enter() -> io::Result<Self> {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err(io::Error::other(
                "interactive mode requires terminal stdin and stdout",
            ));
        }
        let file = rustix::fs::open(
            "/dev/tty",
            OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
            Mode::empty(),
        )?;
        let resize = Resize::install()?;
        crossterm::terminal::enable_raw_mode()?;
        let mut terminal = Self {
            file: file.into(),
            output: Output::default(),
            resize,
            active: true,
        };
        terminal.control(ENTER)?;
        Ok(terminal)
    }

    pub fn size(&self) -> io::Result<(u16, u16)> {
        crossterm::terminal::size()
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }

    pub fn resize(&self) -> BorrowedFd<'_> {
        self.resize.fd()
    }

    pub fn resized(&mut self) -> bool {
        self.resize.changed()
    }

    pub fn offer(&mut self, frame: Vec<u8>) -> io::Result<()> {
        self.output.offer(frame)
    }
    pub fn present(&mut self, paint: crate::Paint) -> io::Result<()> {
        self.output.present(paint)
    }

    pub fn copy(&mut self, copy: &crate::Copy) -> bool {
        self.output.copy(copy)
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.output.flush(&mut self.file)
    }

    pub fn writing(&self) -> bool {
        self.output.pending()
    }

    pub fn metrics(&self) -> Metrics {
        self.output.metrics()
    }

    pub fn measure(&mut self) -> Metrics {
        self.output.measure()
    }

    pub fn frame(&mut self) -> Option<Frame> {
        self.output.frame()
    }

    pub fn finish(&mut self) -> io::Result<()> {
        if !self.active {
            return Ok(());
        }
        self.active = false;
        let mut failures = Vec::new();
        if let Err(error) = self.output.drain(&mut self.file) {
            failures.push(format!(
                "output incomplete; copied effects unknown: {error}"
            ));
            if let Err(error) = self.control(b"\x18\x1b\\") {
                failures.push(format!("output cancellation: {error}"));
            }
        }
        if let Err(error) = crossterm::terminal::disable_raw_mode() {
            failures.push(format!("terminal mode: {error}"));
        }
        if let Err(error) = self.control(LEAVE) {
            failures.push(format!("display: {error}"));
        }
        self.resize.restore();
        if failures.is_empty() {
            Ok(())
        } else {
            Err(io::Error::other(failures.join("; ")))
        }
    }

    fn control(&mut self, bytes: &[u8]) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_millis(250);
        let mut offset = 0;
        while offset < bytes.len() {
            match self.file.write(&bytes[offset..]) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "terminal output closed",
                    ));
                }
                Ok(count) => offset += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(2))
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            let _ = writeln!(io::stderr(), "bagua terminal restoration failed: {error}");
        }
    }
}
