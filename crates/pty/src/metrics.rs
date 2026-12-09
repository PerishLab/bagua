use crate::Transfer;
use std::{
    array::from_fn,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

pub const BUCKETS: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Histogram {
    pub buckets: [u64; BUCKETS],
    pub samples: u64,
    pub total: u64,
    pub peak: u64,
}

impl Histogram {
    pub fn record(&mut self, value: u64) {
        let slot = index(value);
        self.buckets[slot] = self.buckets[slot].saturating_add(1);
        self.samples = self.samples.saturating_add(1);
        self.total = self.total.saturating_add(value);
        if value > self.peak {
            self.peak = value;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flow {
    pub bytes: u64,
    pub calls: u64,
    pub short: u64,
}

impl Flow {
    pub fn record(&mut self, count: usize, limit: usize) {
        self.calls = self.calls.saturating_add(1);
        self.bytes = self.bytes.saturating_add(count as u64);
        if count > 0 && count < limit {
            self.short = self.short.saturating_add(1);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counter {
    pub bytes: u64,
    pub calls: u64,
}

impl Counter {
    pub fn record(&mut self, count: usize) {
        self.calls = self.calls.saturating_add(1);
        self.bytes = self.bytes.saturating_add(count as u64);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Metrics {
    pub read: Flow,
    pub write: Counter,
    pub probe: Histogram,
}

pub(crate) struct Probe {
    slots: [AtomicU64; BUCKETS],
    summary: [AtomicU64; 3],
}

impl Default for Probe {
    fn default() -> Self {
        Self {
            slots: from_fn(|_| AtomicU64::new(0)),
            summary: from_fn(|_| AtomicU64::new(0)),
        }
    }
}

impl Probe {
    pub fn record(&self, value: u64) {
        let slot = index(value);
        self.slots[slot].fetch_add(1, Ordering::Relaxed);
        self.summary[0].fetch_add(1, Ordering::Relaxed);
        self.summary[1].fetch_add(value, Ordering::Relaxed);
        self.summary[2].fetch_max(value, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> Histogram {
        Histogram {
            buckets: from_fn(|slot| self.slots[slot].load(Ordering::Relaxed)),
            samples: self.summary[0].load(Ordering::Relaxed),
            total: self.summary[1].load(Ordering::Relaxed),
            peak: self.summary[2].load(Ordering::Relaxed),
        }
    }
}

#[derive(Default)]
pub(crate) struct Stats {
    read: Flow,
    write: Counter,
    probe: Probe,
}

impl Stats {
    pub fn read(&mut self, transfer: Transfer, limit: usize) {
        let count = match transfer {
            Transfer::Bytes(count) => count,
            Transfer::Pending | Transfer::Eof => 0,
        };
        self.read.record(count, limit);
    }

    pub fn write(&mut self, transfer: Transfer) {
        let count = match transfer {
            Transfer::Bytes(count) => count,
            Transfer::Pending | Transfer::Eof => 0,
        };
        self.write.record(count);
    }

    pub fn probe(&self, elapsed: Duration) {
        let micros = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
        self.probe.record(micros);
    }

    pub fn snapshot(&self) -> Metrics {
        Metrics {
            read: self.read,
            write: self.write,
            probe: self.probe.snapshot(),
        }
    }
}

fn index(value: u64) -> usize {
    if value == 0 {
        0
    } else {
        (value.ilog2() as usize).min(BUCKETS - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::{BUCKETS, Counter, Flow, Histogram, Metrics, Stats};
    use crate::Transfer;
    use std::time::Duration;

    #[test]
    fn buckets() {
        let mut histogram = Histogram::default();
        for value in [0u64, 1, 2, 3, 4, 7, 8, 15, 16, 32_767, 32_768, u64::MAX] {
            histogram.record(value);
        }
        assert_eq!(histogram.buckets[0], 2);
        assert_eq!(histogram.buckets[1], 2);
        assert_eq!(histogram.buckets[2], 2);
        assert_eq!(histogram.buckets[3], 2);
        assert_eq!(histogram.buckets[4], 1);
        assert_eq!(histogram.buckets[14], 1);
        assert_eq!(histogram.buckets[BUCKETS - 1], 2);
        assert_eq!(histogram.samples, 12);
        assert_eq!(histogram.peak, u64::MAX);
        assert_eq!(histogram.total, u64::MAX);
    }

    #[test]
    fn boundaries() {
        let mut histogram = Histogram::default();
        for shift in 0..BUCKETS {
            let value = 1u64 << shift;
            histogram.record(value);
            assert_eq!(histogram.buckets[shift], 1);
        }
        assert_eq!(histogram.samples, BUCKETS as u64);
        assert_eq!(histogram.peak, 1u64 << (BUCKETS - 1));
        assert_eq!(histogram.total, (1u64 << BUCKETS) - 1);
    }

    #[test]
    fn counters() {
        let mut flow = Flow::default();
        flow.record(0, 4096);
        flow.record(128, 4096);
        flow.record(4096, 4096);
        flow.record(16, 16);
        flow.record(15, 16);
        assert_eq!(
            flow,
            Flow {
                bytes: 4255,
                calls: 5,
                short: 2,
            }
        );

        let mut counter = Counter::default();
        counter.record(0);
        counter.record(10);
        counter.record(25);
        assert_eq!(
            counter,
            Counter {
                bytes: 35,
                calls: 3,
            }
        );
    }

    #[test]
    fn snapshot() {
        let mut stats = Stats::default();
        stats.read(Transfer::Pending, 4096);
        stats.read(Transfer::Eof, 4096);
        stats.read(Transfer::Bytes(100), 4096);
        stats.read(Transfer::Bytes(4096), 4096);
        stats.write(Transfer::Pending);
        stats.write(Transfer::Eof);
        stats.write(Transfer::Bytes(0));
        stats.write(Transfer::Bytes(42));
        stats.probe(Duration::from_micros(64));
        stats.probe(Duration::from_micros(1024));
        let metrics: Metrics = stats.snapshot();
        assert_eq!(metrics.read.bytes, 4196);
        assert_eq!(metrics.read.calls, 4);
        assert_eq!(metrics.read.short, 1);
        assert_eq!(metrics.write.bytes, 42);
        assert_eq!(metrics.write.calls, 4);
        assert_eq!(metrics.probe.samples, 2);
        assert_eq!(metrics.probe.total, 1088);
        assert_eq!(metrics.probe.peak, 1024);
        assert_eq!(metrics.probe.buckets[6], 1);
        assert_eq!(metrics.probe.buckets[10], 1);
    }
}
