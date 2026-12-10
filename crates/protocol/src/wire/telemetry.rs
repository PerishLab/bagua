use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Histogram {
    pub buckets: [u64; 16],
    pub samples: u64,
    pub total: u64,
    pub peak: u64,
}

impl Histogram {
    pub fn record(&mut self, value: u64) {
        let index = value.max(1).ilog2().min(15) as usize;
        self.buckets[index] = self.buckets[index].saturating_add(1);
        self.samples = self.samples.saturating_add(1);
        self.total = self.total.saturating_add(value);
        self.peak = self.peak.max(value);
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
