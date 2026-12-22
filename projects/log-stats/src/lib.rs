//! Streaming HTTP access-log analyzer (std only, hand-rolled parser).
//!
//! Expected line format (combined-log style plus a trailing response
//! time in milliseconds):
//!
//! ```text
//! 203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] "GET /api/users HTTP/1.1" 200 1234 12.5
//! ```
//!
//! Fields: client IP, ident, user, `[timestamp]`, `"METHOD path
//! HTTP/x.y"`, status (100-599), bytes (integer, or `-` for zero), and
//! response time in milliseconds (non-negative number). Anything that
//! does not match exactly — including blank lines and lines with extra
//! trailing fields — is counted as malformed and skipped, never fatal.
//!
//! The input streams line by line through a reused buffer; lines are
//! never held. Latency percentiles come from a bounded histogram of
//! 1 ms buckets covering [0, 10000) ms plus one overflow bucket, so
//! they are approximate: the reported value is the lower bound of the
//! bucket containing the nearest-rank observation, i.e. within 1 ms
//! below the true percentile for latencies under 10 s, and a floor of
//! 10000 ms when the percentile falls in the overflow bucket. Mean,
//! min, and max latency are exact. Top paths are exact counts, which
//! costs one map entry per distinct path.

use std::collections::HashMap;
use std::io::{self, BufRead};

/// Histogram buckets: index `i` counts latencies in `[i, i+1)` ms for
/// `i < HISTOGRAM_CAP_MS`; the last bucket counts `>= HISTOGRAM_CAP_MS`.
pub const HISTOGRAM_CAP_MS: usize = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed<'a> {
    pub ip: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub status: u16,
    pub bytes: u64,
    pub response_ms: f64,
}

/// Take the next space-separated token from `s`, returning it and the
/// remainder (without the separating space).
fn next_token(s: &str) -> Option<(&str, &str)> {
    let idx = s.find(' ')?;
    if idx == 0 {
        return None;
    }
    Some((&s[..idx], &s[idx + 1..]))
}

/// Parse one log line. Returns `None` for any malformed line.
pub fn parse_line(line: &str) -> Option<Parsed<'_>> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.trim().is_empty() {
        return None;
    }
    let (ip, rest) = next_token(line)?;
    if !ip
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == ':')
    {
        return None;
    }
    let (_ident, rest) = next_token(rest)?;
    let (_user, rest) = next_token(rest)?;

    // [timestamp]
    let rest = rest.strip_prefix('[')?;
    let close = rest.find(']')?;
    if close == 0 {
        return None;
    }
    let rest = rest[close + 1..].strip_prefix(' ')?;

    // "METHOD path HTTP/x.y"
    let rest = rest.strip_prefix('"')?;
    let close = rest.find('"')?;
    let request = &rest[..close];
    let rest = rest[close + 1..].strip_prefix(' ')?;
    let mut parts = request.split(' ');
    let method = parts.next()?;
    let path = parts.next()?;
    let protocol = parts.next()?;
    if parts.next().is_some()
        || method.is_empty()
        || !method.chars().all(|c| c.is_ascii_uppercase())
        || !path.starts_with('/')
        || !protocol.starts_with("HTTP/")
    {
        return None;
    }

    let (status_s, rest) = next_token(rest)?;
    if status_s.len() != 3 || !status_s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let status: u16 = status_s.parse().ok()?;
    if !(100..=599).contains(&status) {
        return None;
    }

    let (bytes_s, rest) = next_token(rest)?;
    let bytes: u64 = if bytes_s == "-" {
        0
    } else {
        if bytes_s.is_empty() || !bytes_s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        bytes_s.parse().ok()?
    };

    // Response time is the last field; nothing may follow it.
    let rt_s = rest.trim_end();
    if rt_s.is_empty() || rt_s.contains(' ') {
        return None;
    }
    let response_ms: f64 = rt_s.parse().ok()?;
    if !response_ms.is_finite() || response_ms < 0.0 {
        return None;
    }

    Some(Parsed {
        ip,
        method,
        path,
        status,
        bytes,
        response_ms,
    })
}

#[derive(Debug, Clone)]
pub struct Report {
    pub total_lines: u64,
    pub requests: u64,
    pub malformed: u64,
    /// Counts for 1xx, 2xx, 3xx, 4xx, 5xx (index = class - 1).
    pub status_classes: [u64; 5],
    pub bytes_total: u64,
    pub latency_count: u64,
    pub latency_sum_ms: f64,
    pub latency_min_ms: Option<f64>,
    pub latency_max_ms: Option<f64>,
    histogram: Vec<u64>,
    pub paths: HashMap<String, u64>,
    pub methods: HashMap<String, u64>,
}

impl Default for Report {
    fn default() -> Self {
        Self::new()
    }
}

impl Report {
    pub fn new() -> Self {
        Report {
            total_lines: 0,
            requests: 0,
            malformed: 0,
            status_classes: [0; 5],
            bytes_total: 0,
            latency_count: 0,
            latency_sum_ms: 0.0,
            latency_min_ms: None,
            latency_max_ms: None,
            histogram: vec![0; HISTOGRAM_CAP_MS + 1],
            paths: HashMap::new(),
            methods: HashMap::new(),
        }
    }

    pub fn add_line(&mut self, line: &str) {
        self.total_lines += 1;
        let Some(p) = parse_line(line) else {
            self.malformed += 1;
            return;
        };
        self.requests += 1;
        self.status_classes[(p.status / 100 - 1) as usize] += 1;
        self.bytes_total = self.bytes_total.saturating_add(p.bytes);
        self.latency_count += 1;
        self.latency_sum_ms += p.response_ms;
        self.latency_min_ms = Some(match self.latency_min_ms {
            Some(m) => m.min(p.response_ms),
            None => p.response_ms,
        });
        self.latency_max_ms = Some(match self.latency_max_ms {
            Some(m) => m.max(p.response_ms),
            None => p.response_ms,
        });
        let bucket = if p.response_ms >= HISTOGRAM_CAP_MS as f64 {
            HISTOGRAM_CAP_MS
        } else {
            p.response_ms as usize
        };
        self.histogram[bucket] += 1;
        *self.paths.entry(p.path.to_string()).or_insert(0) += 1;
        *self.methods.entry(p.method.to_string()).or_insert(0) += 1;
    }

    /// 5xx share of requests; `None` when there are no requests.
    pub fn error_rate(&self) -> Option<f64> {
        if self.requests == 0 {
            None
        } else {
            Some(self.status_classes[4] as f64 / self.requests as f64)
        }
    }

    /// 4xx share of requests; `None` when there are no requests.
    pub fn client_error_rate(&self) -> Option<f64> {
        if self.requests == 0 {
            None
        } else {
            Some(self.status_classes[3] as f64 / self.requests as f64)
        }
    }

    pub fn latency_mean_ms(&self) -> Option<f64> {
        if self.latency_count == 0 {
            None
        } else {
            Some(self.latency_sum_ms / self.latency_count as f64)
        }
    }

    /// Approximate percentile from the 1 ms histogram: nearest-rank
    /// (`rank = ceil(p/100 * n)`), reported as the lower bound of the
    /// bucket containing that observation. Within 1 ms below the true
    /// value under the 10 s cap; 10000.0 is a floor in the overflow
    /// bucket. `None` when there are no observations.
    pub fn latency_percentile_ms(&self, p: f64) -> Option<f64> {
        if self.latency_count == 0 {
            return None;
        }
        let rank = ((p / 100.0) * self.latency_count as f64).ceil() as u64;
        let rank = rank.clamp(1, self.latency_count);
        let mut seen: u64 = 0;
        for (bucket, &count) in self.histogram.iter().enumerate() {
            seen += count;
            if seen >= rank {
                return Some(bucket as f64);
            }
        }
        Some(HISTOGRAM_CAP_MS as f64)
    }

    /// Top `k` paths: count descending, ties by path ascending so the
    /// output is deterministic.
    pub fn top_paths(&self, k: usize) -> Vec<(&str, u64)> {
        let mut all: Vec<(&str, u64)> =
            self.paths.iter().map(|(p, &c)| (p.as_str(), c)).collect();
        all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        all.truncate(k);
        all
    }

    /// Method counts sorted by method name.
    pub fn methods_sorted(&self) -> Vec<(&str, u64)> {
        let mut all: Vec<(&str, u64)> =
            self.methods.iter().map(|(m, &c)| (m.as_str(), c)).collect();
        all.sort_by(|a, b| a.0.cmp(b.0));
        all
    }
}

/// Stream `reader` line by line into a report. One line buffer is
/// reused; invalid UTF-8 surfaces as an I/O error from `read_line`.
pub fn analyze<R: BufRead>(mut reader: R) -> io::Result<Report> {
    let mut report = Report::new();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        report.add_line(&line);
    }
    Ok(report)
}

fn fmt_opt(v: Option<f64>, decimals: usize) -> String {
    match v {
        Some(x) => format!("{x:.decimals$}"),
        None => "n/a".to_string(),
    }
}

pub fn format_human(report: &Report, top: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "lines: {} (requests {}, malformed {})\n",
        report.total_lines, report.requests, report.malformed
    ));
    let c = &report.status_classes;
    out.push_str(&format!(
        "status: 1xx {}  2xx {}  3xx {}  4xx {}  5xx {}\n",
        c[0], c[1], c[2], c[3], c[4]
    ));
    out.push_str(&format!(
        "error rate (5xx): {}  client error rate (4xx): {}\n",
        fmt_opt(report.error_rate().map(|r| r * 100.0), 2)
            + if report.requests > 0 { "%" } else { "" },
        fmt_opt(report.client_error_rate().map(|r| r * 100.0), 2)
            + if report.requests > 0 { "%" } else { "" },
    ));
    out.push_str(&format!("bytes total: {}\n", report.bytes_total));
    out.push_str(&format!(
        "latency ms: mean {}  min {}  max {}  p50 {}  p95 {}  p99 {}\n",
        fmt_opt(report.latency_mean_ms(), 2),
        fmt_opt(report.latency_min_ms, 2),
        fmt_opt(report.latency_max_ms, 2),
        fmt_opt(report.latency_percentile_ms(50.0), 0),
        fmt_opt(report.latency_percentile_ms(95.0), 0),
        fmt_opt(report.latency_percentile_ms(99.0), 0),
    ));
    let methods = report.methods_sorted();
    if !methods.is_empty() {
        let parts: Vec<String> = methods.iter().map(|(m, n)| format!("{m} {n}")).collect();
        out.push_str(&format!("methods: {}\n", parts.join("  ")));
    }
    out.push_str(&format!("top paths (top {top}):\n"));
    for (path, count) in report.top_paths(top) {
        out.push_str(&format!("  {count:>8}  {path}\n"));
    }
    out
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn json_num(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{x}"),
        _ => "null".to_string(),
    }
}

pub fn to_json(report: &Report, top: usize) -> String {
    let c = &report.status_classes;
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!("  \"total_lines\": {},\n", report.total_lines));
    out.push_str(&format!("  \"requests\": {},\n", report.requests));
    out.push_str(&format!("  \"malformed\": {},\n", report.malformed));
    out.push_str(&format!(
        "  \"status_classes\": {{\"1xx\": {}, \"2xx\": {}, \"3xx\": {}, \"4xx\": {}, \"5xx\": {}}},\n",
        c[0], c[1], c[2], c[3], c[4]
    ));
    out.push_str(&format!(
        "  \"error_rate\": {},\n",
        json_num(report.error_rate())
    ));
    out.push_str(&format!(
        "  \"client_error_rate\": {},\n",
        json_num(report.client_error_rate())
    ));
    out.push_str(&format!("  \"bytes_total\": {},\n", report.bytes_total));
    out.push_str(&format!(
        "  \"latency_ms\": {{\"count\": {}, \"mean\": {}, \"min\": {}, \"max\": {}, \"p50\": {}, \"p95\": {}, \"p99\": {}}},\n",
        report.latency_count,
        json_num(report.latency_mean_ms()),
        json_num(report.latency_min_ms),
        json_num(report.latency_max_ms),
        json_num(report.latency_percentile_ms(50.0)),
        json_num(report.latency_percentile_ms(95.0)),
        json_num(report.latency_percentile_ms(99.0)),
    ));
    let methods: Vec<String> = report
        .methods_sorted()
        .iter()
        .map(|(m, n)| format!("\"{}\": {}", json_escape(m), n))
        .collect();
    out.push_str(&format!("  \"methods\": {{{}}},\n", methods.join(", ")));
    out.push_str("  \"top_paths\": [");
    let tops: Vec<String> = report
        .top_paths(top)
        .iter()
        .map(|(p, n)| format!("{{\"path\": \"{}\", \"count\": {}}}", json_escape(p), n))
        .collect();
    out.push_str(&tops.join(", "));
    out.push_str("]\n}\n");
    out
}
