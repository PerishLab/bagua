#[cfg(test)]
mod checks;
use crate::{Copy, Paint};
use protocol::wire::Histogram;
use std::{
    collections::VecDeque,
    io::{self, Write},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub render: u64,
    pub write: u64,
    pub bytes: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Metrics {
    pub frames: u64,
    pub bytes: u64,
    pub splits: u64,
    pub resizes: u64,
    pub reports: u64,
    pub projections: u64,
    pub scrolls: u64,
    pub flush: Histogram,
}

#[derive(Default)]
pub(super) struct Output {
    active: Option<Writing>,
    latest: Option<View>,
    baseline: Option<Paint>,
    copies: VecDeque<Copy>,
    bytes: usize,
    count: usize,
    metrics: Metrics,
    previous: Histogram,
    frame: Option<Frame>,
}

struct Writing {
    bytes: Vec<u8>,
    offset: usize,
    reliable: bool,
    paint: Option<Paint>,
    render: u64,
    write: u64,
}

enum View {
    Raw(Vec<u8>),
    Paint(Paint),
}

impl Output {
    pub fn offer(&mut self, frame: Vec<u8>) -> io::Result<()> {
        if frame.len() > 4_194_304 {
            return Err(io::Error::other("presentation exceeds its byte budget"));
        }
        self.latest = Some(View::Raw(frame));
        Ok(())
    }

    pub fn present(&mut self, paint: Paint) -> io::Result<()> {
        paint
            .check()
            .map_err(|_| io::Error::other("presentation exceeds its byte budget"))?;
        self.latest = Some(View::Paint(paint));
        Ok(())
    }

    pub fn copy(&mut self, copy: &Copy) -> bool {
        if self.count >= 4 || self.bytes + copy.0.len() > 2_097_152 {
            return false;
        }
        self.bytes += copy.0.len();
        self.count += 1;
        self.copies.push_back(copy.clone());
        true
    }

    pub fn pending(&self) -> bool {
        self.active.is_some() || !self.copies.is_empty() || self.latest.is_some()
    }

    pub fn metrics(&self) -> Metrics {
        self.metrics
    }

    pub fn measure(&mut self) -> Metrics {
        Metrics {
            flush: self.metrics.flush.interval(&mut self.previous),
            ..self.metrics
        }
    }

    pub fn frame(&mut self) -> Option<Frame> {
        self.frame.take()
    }

    pub fn flush(&mut self, writer: &mut impl Write) -> io::Result<()> {
        if !self.pending() {
            return Ok(());
        }
        let start = Instant::now();
        let result = self.advance(writer);
        self.metrics
            .flush
            .record(start.elapsed().as_micros().min(u128::from(u64::MAX)) as u64);
        result
    }

    fn advance(&mut self, writer: &mut impl Write) -> io::Result<()> {
        for _ in 0..128 {
            self.prepare();
            let Some(active) = &mut self.active else {
                break;
            };
            let start = Instant::now();
            let Some(count) = active.write(writer)? else {
                active.write = active.write.saturating_add(micros(start.elapsed()));
                break;
            };
            active.write = active.write.saturating_add(micros(start.elapsed()));
            self.metrics.bytes = self.metrics.bytes.saturating_add(count as u64);
            if active.offset == active.bytes.len() {
                self.complete();
            } else if !active.reliable {
                self.metrics.splits = self.metrics.splits.saturating_add(1);
            }
        }
        Ok(())
    }

    fn prepare(&mut self) {
        if self.active.is_none() {
            self.active = self
                .copies
                .pop_front()
                .map(|copy| Writing {
                    bytes: copy.0,
                    offset: 0,
                    reliable: true,
                    paint: None,
                    render: 0,
                    write: 0,
                })
                .or_else(|| {
                    self.latest.take().map(|view| match view {
                        View::Raw(bytes) => Writing {
                            bytes,
                            offset: 0,
                            reliable: false,
                            paint: None,
                            render: 0,
                            write: 0,
                        },
                        View::Paint(paint) => {
                            let start = Instant::now();
                            let bytes = paint.render(self.baseline.as_ref());
                            let render = micros(start.elapsed());
                            Writing {
                                bytes,
                                offset: 0,
                                reliable: false,
                                paint: Some(paint),
                                render,
                                write: 0,
                            }
                        }
                    })
                });
        }
    }

    fn complete(&mut self) {
        let active = self.active.take().unwrap();
        if active.reliable {
            self.bytes -= active.bytes.len();
            self.count -= 1;
        } else {
            self.baseline = active.paint;
            self.frame = Some(Frame {
                render: active.render,
                write: active.write,
                bytes: active.bytes.len().min(u32::MAX as usize) as u32,
            });
            self.metrics.frames = self
                .metrics
                .frames
                .saturating_add(u64::from(!active.bytes.is_empty()));
        }
    }

    pub fn drain(&mut self, writer: &mut impl Write) -> io::Result<()> {
        self.latest = None;
        let deadline = Instant::now() + Duration::from_millis(250);
        while self.pending() {
            self.flush(writer)?;
            if !self.pending() {
                break;
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "terminal output drain",
                ));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }
}

impl Writing {
    fn write(&mut self, writer: &mut impl Write) -> io::Result<Option<usize>> {
        let length = (self.bytes.len() - self.offset).min(65_536);
        if length == 0 {
            return Ok(Some(0));
        }
        match writer.write(&self.bytes[self.offset..self.offset + length]) {
            Ok(0) => Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "terminal output closed",
            )),
            Ok(count) => {
                self.offset += count;
                Ok(Some(count))
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
}

fn micros(elapsed: Duration) -> u64 {
    elapsed.as_micros().min(u128::from(u64::MAX)) as u64
}
