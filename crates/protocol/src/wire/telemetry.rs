use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Histogram {
    pub buckets: [u64; 16],
    pub samples: u64,
    pub total: u64,
    pub peak: u64,
    #[serde(skip)]
    recent: u64,
}

impl PartialEq for Histogram {
    fn eq(&self, other: &Self) -> bool {
        self.buckets == other.buckets
            && (self.samples, self.total, self.peak) == (other.samples, other.total, other.peak)
    }
}

impl Eq for Histogram {}

impl Histogram {
    pub fn record(&mut self, value: u64) {
        let index = value.max(1).ilog2().min(15) as usize;
        self.buckets[index] = self.buckets[index].saturating_add(1);
        self.samples = self.samples.saturating_add(1);
        self.total = self.total.saturating_add(value);
        self.peak = self.peak.max(value);
        self.recent = self.recent.max(value);
    }

    pub fn merge(&mut self, other: Self) {
        for (slot, count) in self.buckets.iter_mut().zip(other.buckets) {
            *slot = slot.saturating_add(count);
        }
        self.samples = self.samples.saturating_add(other.samples);
        self.total = self.total.saturating_add(other.total);
        self.peak = self.peak.max(other.peak);
        self.recent = self.recent.max(other.peak);
    }

    pub fn interval(&mut self, previous: &mut Self) -> Self {
        let interval = Self {
            buckets: std::array::from_fn(|index| {
                self.buckets[index].saturating_sub(previous.buckets[index])
            }),
            samples: self.samples.saturating_sub(previous.samples),
            total: self.total.saturating_sub(previous.total),
            peak: std::mem::take(&mut self.recent),
            recent: 0,
        };
        *previous = *self;
        interval
    }

    pub fn quantile(&self, permille: u16) -> u64 {
        if self.samples == 0 {
            return 0;
        }
        let mut rank = (u128::from(self.samples) * u128::from(permille.min(1000)))
            .div_ceil(1000)
            .max(1) as u64;
        for (index, &count) in self.buckets[..15].iter().enumerate() {
            if count >= rank {
                return self.peak.min((1 << (index + 1)) - 1);
            }
            rank -= count;
        }
        self.peak
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Telemetry {
    pub host: Loop,
    pub pty: Pty,
    pub terminal: Engine,
    pub ipc: Ipc,
}

impl Telemetry {
    pub fn interval(&mut self, previous: &mut Self) -> Self {
        let mut current = *self;
        current.host.tick = self.host.tick.interval(&mut previous.host.tick);
        current.host.rpc = self.host.rpc.interval(&mut previous.host.rpc);
        current.host.probe = self.host.probe.interval(&mut previous.host.probe);
        current.pty.write = self.pty.write.interval(&mut previous.pty.write);
        current.pty.response = self.pty.response.interval(&mut previous.pty.response);
        current.pty.publish = self.pty.publish.interval(&mut previous.pty.publish);
        current.terminal.feed = self.terminal.feed.interval(&mut previous.terminal.feed);
        current.terminal.snapshot = self
            .terminal
            .snapshot
            .interval(&mut previous.terminal.snapshot);
        current.terminal.history = self
            .terminal
            .history
            .interval(&mut previous.terminal.history);
        current.ipc.encode = self.ipc.encode.interval(&mut previous.ipc.encode);
        current.ipc.frame = self.ipc.frame.interval(&mut previous.ipc.frame);
        current
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Loop {
    pub ticks: u64,
    pub idle: u64,
    pub handles: u64,
    pub tick: Histogram,
    pub rpc: Histogram,
    pub probe: Histogram,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pty {
    pub rx: u64,
    pub tx: u64,
    pub reads: u64,
    pub short: u64,
    pub encoded: u64,
    pub evicted: u64,
    pub write: Histogram,
    pub response: Histogram,
    pub publish: Histogram,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Engine {
    pub bytes: u64,
    pub revisions: u64,
    pub coalesced: u64,
    pub published: u64,
    pub resizes: u64,
    pub vertical: u64,
    pub scrolled: u64,
    pub clears: u64,
    pub openings: u64,
    pub feed: Histogram,
    pub snapshot: Histogram,
    pub history: Histogram,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Transition {
    pub sequence: u64,
    pub pane: u64,
    pub gap: u64,
    pub width: (u16, u16),
    pub height: (u16, u16),
    pub cursor: (u16, u16, u16),
    pub shifted: u16,
    pub alternate: bool,
    pub delay: u64,
    pub span: u64,
    pub bytes: u64,
    pub reads: u64,
    pub frames: u64,
    pub scrolled: u64,
    pub clears: u64,
    pub rewinds: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ipc {
    #[serde(rename = "highwater")]
    pub peak: u64,
    pub drops: u64,
    pub partials: u64,
    pub encode: Histogram,
    pub frame: Histogram,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Echo {
    pub send: Histogram,
    pub echo: Histogram,
    pub wait: Histogram,
    pub paint: Histogram,
    pub write: Histogram,
    pub total: Histogram,
}

impl Echo {
    pub fn merge(&mut self, other: Self) {
        self.send.merge(other.send);
        self.echo.merge(other.echo);
        self.wait.merge(other.wait);
        self.paint.merge(other.paint);
        self.write.merge(other.write);
        self.total.merge(other.total);
    }

    pub fn interval(&mut self, previous: &mut Self) -> Self {
        Self {
            send: self.send.interval(&mut previous.send),
            echo: self.echo.interval(&mut previous.echo),
            wait: self.wait.interval(&mut previous.wait),
            paint: self.paint.interval(&mut previous.paint),
            write: self.write.interval(&mut previous.write),
            total: self.total.interval(&mut previous.total),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Slow {
    pub pane: u64,
    pub send: u64,
    pub echo: u64,
    pub wait: u64,
    pub paint: u64,
    pub write: u64,
    pub total: u64,
    pub rows: u16,
    pub bytes: u32,
    pub priority: bool,
    pub screen: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Client {
    pub echo: Echo,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slow: Vec<Slow>,
}

impl Client {
    pub fn check(&self) -> Result<(), crate::Failure> {
        if self.slow.len() > 16 {
            return Err(crate::Failure::Payload);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let parsed: Telemetry = serde_json::from_str(r#"{"pty":{"tx":4}}"#).unwrap();
        assert_eq!(parsed.pty.tx, 4);
        assert_eq!(parsed.pty.write, Histogram::default());
        assert_eq!(parsed.pty.response, Histogram::default());
        assert_eq!(parsed.pty.publish, Histogram::default());
    }

    #[test]
    fn interval() {
        let mut current = Telemetry::default();
        let mut previous = Telemetry::default();
        current.pty.write.record(120);
        current.pty.response.record(4_500);
        current.pty.publish.record(80);
        let first = current.interval(&mut previous);
        assert_eq!(first.pty.write.samples, 1);
        assert_eq!(first.pty.write.peak, 120);
        assert_eq!(first.pty.response.samples, 1);
        assert_eq!(first.pty.response.peak, 4_500);
        assert_eq!(first.pty.publish.samples, 1);
        assert_eq!(first.pty.publish.peak, 80);
        let second = current.interval(&mut previous);
        assert_eq!(second.pty.write.samples, 0);
        assert_eq!(second.pty.response.samples, 0);
        assert_eq!(second.pty.publish.samples, 0);
    }
}
