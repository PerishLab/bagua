use locus::{Candidate, Context, Engine};
use protocol::wire::{Histogram, Telemetry};
use serde_json::{Map, Value, json};

pub(super) fn host(engine: &'static Engine, context: Context) -> impl FnMut(Telemetry) + Send {
    let mut previous = Telemetry::default();
    move |current| {
        emit(engine, &context, "host", aggregate(current, previous));
        previous = current;
    }
}

fn aggregate(current: Telemetry, previous: Telemetry) -> Map<String, Value> {
    let mut values = Map::new();
    let counters = [
        ("host.ticks", current.host.ticks, previous.host.ticks),
        ("host.idle", current.host.idle, previous.host.idle),
        ("pty.rx", current.pty.rx, previous.pty.rx),
        ("pty.tx", current.pty.tx, previous.pty.tx),
        ("pty.reads", current.pty.reads, previous.pty.reads),
        ("pty.short", current.pty.short, previous.pty.short),
        ("pty.encoded", current.pty.encoded, previous.pty.encoded),
        ("pty.evicted", current.pty.evicted, previous.pty.evicted),
        (
            "terminal.bytes",
            current.terminal.bytes,
            previous.terminal.bytes,
        ),
        (
            "terminal.revisions",
            current.terminal.revisions,
            previous.terminal.revisions,
        ),
        (
            "terminal.coalesced",
            current.terminal.coalesced,
            previous.terminal.coalesced,
        ),
        (
            "terminal.published",
            current.terminal.published,
            previous.terminal.published,
        ),
        (
            "terminal.resizes",
            current.terminal.resizes,
            previous.terminal.resizes,
        ),
        (
            "terminal.vertical",
            current.terminal.vertical,
            previous.terminal.vertical,
        ),
        (
            "terminal.scrolled",
            current.terminal.scrolled,
            previous.terminal.scrolled,
        ),
        (
            "terminal.clears",
            current.terminal.clears,
            previous.terminal.clears,
        ),
        (
            "terminal.openings",
            current.terminal.openings,
            previous.terminal.openings,
        ),
        ("ipc.drops", current.ipc.drops, previous.ipc.drops),
        ("ipc.partials", current.ipc.partials, previous.ipc.partials),
    ];
    for (name, current, previous) in counters {
        metric(
            &mut values,
            name,
            "counter",
            current.saturating_sub(previous),
        );
    }
    metric(&mut values, "host.handles", "gauge", current.host.handles);
    metric(&mut values, "ipc.highwater", "gauge", current.ipc.peak);
    let histograms = [
        ("host.tick", current.host.tick, previous.host.tick),
        ("host.rpc", current.host.rpc, previous.host.rpc),
        ("host.probe", current.host.probe, previous.host.probe),
        (
            "terminal.feed",
            current.terminal.feed,
            previous.terminal.feed,
        ),
        (
            "terminal.snapshot",
            current.terminal.snapshot,
            previous.terminal.snapshot,
        ),
        (
            "terminal.history",
            current.terminal.history,
            previous.terminal.history,
        ),
        ("ipc.encode", current.ipc.encode, previous.ipc.encode),
        ("ipc.frame", current.ipc.frame, previous.ipc.frame),
    ];
    for (name, current, previous) in histograms {
        quantiles(&mut values, name, current, previous);
    }
    values
}

pub(crate) fn client(
    context: &Context,
    current: client::tty::Metrics,
    previous: client::tty::Metrics,
) {
    let Some((engine, _)) = super::view() else {
        return;
    };
    let mut values = Map::new();
    let counters = [
        ("tty.frames", current.frames, previous.frames),
        ("tty.bytes", current.bytes, previous.bytes),
        ("tty.splits", current.splits, previous.splits),
        ("tty.resizes", current.resizes, previous.resizes),
        ("tty.reports", current.reports, previous.reports),
        ("tty.projections", current.projections, previous.projections),
        ("tty.scrolls", current.scrolls, previous.scrolls),
    ];
    for (name, current, previous) in counters {
        metric(
            &mut values,
            name,
            "counter",
            current.saturating_sub(previous),
        );
    }
    quantiles(&mut values, "tty.flush", current.flush, previous.flush);
    emit(engine, context, "client", values);
}

fn metric(values: &mut Map<String, Value>, name: &str, kind: &'static str, value: u64) {
    values.insert(name.into(), json!({"kind": kind, "value": value}));
}

fn quantiles(values: &mut Map<String, Value>, name: &str, current: Histogram, previous: Histogram) {
    let window = Histogram {
        buckets: std::array::from_fn(|slot| {
            current.buckets[slot].saturating_sub(previous.buckets[slot])
        }),
        samples: current.samples.saturating_sub(previous.samples),
        total: current.total.saturating_sub(previous.total),
        peak: current.peak,
    };
    if window.samples > 0 {
        for (suffix, rank) in [("p50", 500), ("p95", 950), ("p99", 990)] {
            metric(
                values,
                &format!("{name}.{suffix}"),
                "gauge",
                window.quantile(rank),
            );
        }
    }
}

fn emit(engine: &Engine, context: &Context, source: &'static str, values: Map<String, Value>) {
    let payload = json!({"event": "runtime.metrics", "source": source, "metrics": values});
    let _ = locus::record!(engine, context, Candidate::event(payload));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric() {
        let mut sample = Telemetry::default();
        sample.pty.rx = 123;
        sample.terminal.resizes = 4;
        sample.terminal.vertical = 3;
        sample.terminal.scrolled = 27;
        sample.terminal.clears = 2;
        sample.terminal.openings = 1;
        for value in [2, 12, 20, 40, 82] {
            sample.host.tick.record(value);
        }
        let values = aggregate(sample, Telemetry::default());
        assert_eq!(values["pty.rx"], json!({"kind": "counter", "value": 123}));
        assert_eq!(
            values["terminal.resizes"],
            json!({"kind": "counter", "value": 4})
        );
        assert_eq!(
            values["terminal.vertical"],
            json!({"kind": "counter", "value": 3})
        );
        assert_eq!(
            values["terminal.scrolled"],
            json!({"kind": "counter", "value": 27})
        );
        assert_eq!(
            values["terminal.clears"],
            json!({"kind": "counter", "value": 2})
        );
        assert_eq!(
            values["terminal.openings"],
            json!({"kind": "counter", "value": 1})
        );
        assert_eq!(values["host.tick.p50"]["value"], 31);
        assert!(values.values().all(|metric| metric["value"].is_u64()));
        assert!(
            values
                .values()
                .all(|metric| matches!(metric["kind"].as_str(), Some("counter" | "gauge")))
        );
        let resize = protocol::Command::Workspace(workspace::Operation::Resize {
            session: workspace::Id::new(1).unwrap(),
            geometry: workspace::Geometry::new(80, 24).unwrap(),
        });
        assert!(matches!(
            super::super::event::kind(&resize),
            Some(super::super::event::Kind::Resize)
        ));
    }
}
