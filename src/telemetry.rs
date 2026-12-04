//! What other monitoring tools can read: Prometheus metrics and OpenTelemetry traces. Never any text.

use std::{
    collections::BTreeMap,
    fmt::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::TimeDelta;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use tokio::{sync::mpsc, time::timeout};

use crate::{
    config::Billing,
    options::Export,
    server::App,
    store::{Outcome, Record},
};

/// Seconds. Answers take long, and so do these steps.
const STEPS: [f64; 10] = [0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0];

#[derive(Default)]
struct Histogram {
    counts: [u64; STEPS.len()],
    sum: f64,
    count: u64,
}

impl Histogram {
    fn add(&mut self, ms: i32) {
        let seconds = ms as f64 / 1000.0;
        self.sum += seconds;
        self.count += 1;
        STEPS.iter().zip(&mut self.counts).filter(|(step, _)| seconds <= **step).for_each(|(_, count)| *count += 1);
    }
}

#[derive(Default)]
struct Numbers {
    /// By metric and labels.
    totals: BTreeMap<(&'static str, String), f64>,
    times: BTreeMap<(&'static str, String), Histogram>,
}

pub struct Telemetry {
    numbers: Mutex<Numbers>,
    traces: mpsc::Sender<Value>,
}

fn label(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " ")
}

fn outcome(record: &Record) -> &'static str {
    match record.outcome {
        Outcome::Ok => "ok",
        Outcome::Error => "error",
        Outcome::Cancelled => "cancelled",
    }
}

impl Telemetry {
    pub fn new() -> (Self, mpsc::Receiver<Value>) {
        let (traces, rx) = mpsc::channel(10_000);
        (Self { numbers: Mutex::default(), traces }, rx)
    }

    pub fn add(&self, record: &Record, export: &Export) {
        if !export.otlp.is_empty() {
            let _ = self.traces.try_send(span(record, export.people));
        }
        let team = record.caller.team.as_deref().unwrap_or_default();
        let model = format!("provider=\"{}\",model=\"{}\",team=\"{}\"", label(&record.provider), label(&record.model), label(team));
        let mut numbers = self.numbers.lock().unwrap();
        let mut count = |name, labels: String, by: f64| *numbers.totals.entry((name, labels)).or_default() += by;
        count("requests", format!("{model},outcome=\"{}\"", outcome(record)), 1.0);
        let u = &record.usage;
        let tokens = [("input", u.input.unwrap_or(0)), ("cache_read", u.cache_read), ("cache_write", u.cache_write + u.cache_write_1h), ("output", u.output.unwrap_or(0))];
        for (kind, n) in tokens.into_iter().filter(|(_, n)| *n > 0) {
            count("tokens", format!("{model},kind=\"{kind}\""), n as f64);
        }
        if let Some(cost) = record.cost_nanousd.filter(|_| record.billing == Billing::Metered) {
            count("cost_dollars", model.clone(), cost as f64 / 1e9);
        }
        if record.outcome == Outcome::Ok {
            numbers.times.entry(("duration_seconds", model.clone())).or_default().add(record.duration_ms);
            if let Some(ms) = record.first_byte_ms {
                numbers.times.entry(("first_words_seconds", model)).or_default().add(ms);
            }
        }
    }

    /// In the format of Prometheus.
    pub fn text(&self) -> String {
        let numbers = self.numbers.lock().unwrap();
        let mut out = String::new();
        let mut last = "";
        for ((name, labels), total) in &numbers.totals {
            if *name != last {
                _ = writeln!(out, "# TYPE meterhouse_{name}_total counter");
                last = name;
            }
            _ = writeln!(out, "meterhouse_{name}_total{{{labels}}} {total}");
        }
        for ((name, labels), h) in &numbers.times {
            if *name != last {
                _ = writeln!(out, "# TYPE meterhouse_{name} histogram");
                last = name;
            }
            for (step, count) in STEPS.iter().zip(h.counts) {
                _ = writeln!(out, "meterhouse_{name}_bucket{{{labels},le=\"{step}\"}} {count}");
            }
            _ = writeln!(out, "meterhouse_{name}_bucket{{{labels},le=\"+Inf\"}} {}", h.count);
            _ = writeln!(out, "meterhouse_{name}_sum{{{labels}}} {}\nmeterhouse_{name}_count{{{labels}}} {}", h.sum, h.count);
        }
        out
    }
}

fn attribute(name: &str, value: Value) -> Option<Value> {
    let value = match value {
        Value::Null => return None,
        Value::String(s) => json!({"stringValue": s}),
        Value::Bool(b) => json!({"boolValue": b}),
        Value::Number(n) if n.is_f64() => json!({"doubleValue": n}),
        Value::Array(all) => json!({"arrayValue": {"values": all.iter().map(|v| json!({"stringValue": v})).collect::<Vec<_>>()}}),
        // Whole numbers travel as text.
        other => json!({"intValue": other.to_string()}),
    };
    Some(json!({"key": name, "value": value}))
}

/// The names come from OpenTelemetry's conventions for generative AI.
fn span(r: &Record, people: bool) -> Value {
    // An app that traces its own work sends where this request belongs: version-trace-parent-flags.
    let parts: Vec<&str> = r.trace.as_deref().unwrap_or_default().split('-').collect();
    let hex = |text: &str, length| text.len() == length && text.bytes().all(|b| b.is_ascii_hexdigit());
    let (trace, parent) = match parts[..] {
        [_, trace, parent, _] if hex(trace, 32) && hex(parent, 16) => (trace.to_string(), parent),
        _ => (format!("{:032x}", rand::random::<u128>()), ""),
    };
    let nanos = |at: chrono::DateTime<chrono::Utc>| at.timestamp_nanos_opt().unwrap_or_default().to_string();
    let c = &r.caller;
    let attributes = [
        ("gen_ai.operation.name", if r.api == "embeddings" { "embeddings" } else { "chat" }.into()),
        ("gen_ai.provider.name", r.provider.clone().into()),
        ("gen_ai.request.model", r.requested_model.clone().into()),
        ("gen_ai.response.model", r.model.clone().into()),
        ("gen_ai.usage.input_tokens", json!(r.usage.input)),
        ("gen_ai.usage.cache_read.input_tokens", r.usage.cache_read.into()),
        ("gen_ai.usage.output_tokens", json!(r.usage.output)),
        ("http.response.status_code", r.status.into()),
        ("error.type", json!(r.error)),
        ("meterhouse.outcome", outcome(r).into()),
        ("meterhouse.cost_usd", json!(r.cost_nanousd.map(|n| n as f64 / 1e9))),
        ("meterhouse.billing", if r.billing == Billing::Seat { "seat" } else { "metered" }.into()),
        ("meterhouse.first_words_ms", json!(r.first_byte_ms)),
        ("meterhouse.cached", r.cached.into()),
        ("meterhouse.key", c.key.clone().into()),
        ("meterhouse.team", json!(c.team)),
        ("meterhouse.project", json!(c.project)),
        ("meterhouse.tags", json!(r.tags)),
        ("gen_ai.conversation.id", json!(r.session)),
        ("gen_ai.agent.name", json!(r.app)),
        ("user.email", if people { c.email.clone().into() } else { Value::Null }),
    ];
    json!({
        "traceId": trace, "spanId": format!("{:016x}", rand::random::<u64>()), "parentSpanId": parent,
        "name": format!("chat {}", r.model), "kind": 3,
        "startTimeUnixNano": nanos(r.started_at),
        "endTimeUnixNano": nanos(r.started_at + TimeDelta::milliseconds(r.duration_ms.into())),
        "attributes": attributes.into_iter().filter_map(|(name, value)| attribute(name, value)).collect::<Vec<_>>(),
        "status": {"code": if r.outcome == Outcome::Error { 2 } else { 0 }},
    })
}

async fn send(app: &App, export: &Export, spans: &[Value]) -> Result<(), String> {
    let mut headers = HeaderMap::new();
    for (name, value) in export.headers.lines().filter_map(|l| l.split_once(':')) {
        let name: HeaderName = name.trim().parse().map_err(|_| format!("{:?} is not a header", name.trim()))?;
        headers.insert(name, HeaderValue::from_str(value.trim()).map_err(|_| "a header has invalid characters")?);
    }
    let body = json!({"resourceSpans": [{
        "resource": {"attributes": [attribute("service.name", "meterhouse".into()), attribute("service.version", env!("CARGO_PKG_VERSION").into())]},
        "scopeSpans": [{"scope": {"name": "meterhouse"}, "spans": spans}],
    }]});
    // Some services only say where traces go.
    let url = if export.otlp.ends_with("/traces") { export.otlp.clone() } else { format!("{}/v1/traces", export.otlp.trim_end_matches('/')) };
    let reply = app.http.post(url).headers(headers).json(&body).timeout(Duration::from_secs(20)).send().await;
    let status = reply.map_err(|e| e.without_url().to_string())?.status();
    if status.is_success() { Ok(()) } else { Err(format!("it answered with status {}", status.as_u16())) }
}

/// Sends an empty list, which every service accepts.
pub async fn test(app: &App) -> anyhow::Result<()> {
    let config = app.config();
    anyhow::ensure!(!config.options.export.otlp.is_empty(), "the address is missing");
    send(app, &config.options.export, &[]).await.map_err(anyhow::Error::msg)
}

pub async fn export_forever(app: &Arc<App>, mut traces: mpsc::Receiver<Value>) {
    let mut spans = vec![];
    loop {
        // Together, but never late.
        let _ = timeout(Duration::from_secs(5), async {
            while spans.len() < 500 && traces.recv_many(&mut spans, 500).await > 0 {}
        })
        .await;
        let config = app.config();
        if spans.is_empty() || config.options.export.otlp.is_empty() {
            spans.clear();
            continue;
        }
        if let Err(problem) = send(app, &config.options.export, &spans).await {
            tracing::warn!(problem, lost = spans.len(), "cannot send traces");
        }
        spans.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_fall_into_steps() {
        let mut h = Histogram::default();
        [100, 900, 1000, 400_000].into_iter().for_each(|ms| h.add(ms));
        assert_eq!((h.counts[0], h.counts[2], h.counts[9], h.count), (1, 3, 3, 4));
    }
}
