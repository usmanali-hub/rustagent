//! Streaming JSONL analysis: per-field numeric statistics and top-value counts.
//!
//! The analyzer reads one line at a time and never holds the whole file in
//! memory. The one deliberate exception is exact percentiles: each numeric
//! field keeps its observed values (8 bytes per value) so p50/p95/p99 are
//! exact rather than estimated. See the project README for the tradeoff.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead};

/// Split a dotted field path like `user.tier` into segments.
pub fn split_path(path: &str) -> Vec<String> {
    path.split('.').map(|s| s.to_string()).collect()
}

/// Look up a dotted path in a JSON value. Segments walk objects by key;
/// a segment that parses as an index walks arrays.
pub fn get_path<'a>(value: &'a Value, path: &[String]) -> Option<&'a Value> {
    let mut cur = value;
    for seg in path {
        match cur {
            Value::Object(map) => cur = map.get(seg)?,
            Value::Array(arr) => {
                let idx: usize = seg.parse().ok()?;
                cur = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(cur)
}

/// Summary statistics for one numeric field.
#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    pub count: usize,
    pub min: f64,
    pub max: f64,
    pub sum: f64,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
}

/// Percentile by linear interpolation between closest ranks (the method
/// numpy calls `linear`): rank = p/100 * (n - 1), interpolated between the
/// two neighbouring sorted values.
fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.len() == 1 {
        return sorted[0];
    }
    let rank = (p / 100.0) * (sorted.len() - 1) as f64;
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    if lo == hi {
        sorted[lo]
    } else {
        sorted[lo] + (sorted[hi] - sorted[lo]) * (rank - lo as f64)
    }
}

/// Accumulates the values of one numeric field.
///
/// Values are kept in a `Vec<f64>` so percentiles are exact. That costs
/// 8 bytes per observed value (plus Vec capacity headroom); see the README
/// for when a reservoir sample would be the better choice.
#[derive(Debug, Default)]
pub struct NumericAccumulator {
    values: Vec<f64>,
    pub missing: u64,
    pub non_numeric: u64,
}

impl NumericAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Observe one record's value for this field: `None` means the path
    /// was absent; a present non-number (including `null`) counts as
    /// non-numeric.
    pub fn observe(&mut self, value: Option<&Value>) {
        match value {
            None => self.missing += 1,
            Some(v) => match v.as_f64() {
                Some(n) => self.values.push(n),
                None => self.non_numeric += 1,
            },
        }
    }

    pub fn count(&self) -> usize {
        self.values.len()
    }

    /// Sort the collected values and compute the summary. `None` when no
    /// numeric value was ever observed.
    pub fn finalize(&mut self) -> Option<Stats> {
        if self.values.is_empty() {
            return None;
        }
        self.values
            .sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let count = self.values.len();
        let sum: f64 = self.values.iter().sum();
        Some(Stats {
            count,
            min: self.values[0],
            max: self.values[count - 1],
            sum,
            mean: sum / count as f64,
            p50: percentile(&self.values, 50.0),
            p95: percentile(&self.values, 95.0),
            p99: percentile(&self.values, 99.0),
        })
    }
}

/// Accumulates value counts for one string field.
#[derive(Debug, Default)]
pub struct TopAccumulator {
    counts: HashMap<String, u64>,
    pub missing: u64,
    pub non_string: u64,
}

impl TopAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn observe(&mut self, value: Option<&Value>) {
        match value {
            None => self.missing += 1,
            Some(Value::String(s)) => *self.counts.entry(s.clone()).or_insert(0) += 1,
            Some(_) => self.non_string += 1,
        }
    }

    pub fn distinct(&self) -> usize {
        self.counts.len()
    }

    /// The `n` most frequent values: count descending, ties broken by
    /// value ascending so output is deterministic across runs.
    pub fn top(&self, n: usize) -> Vec<(String, u64)> {
        let mut items: Vec<(String, u64)> =
            self.counts.iter().map(|(k, v)| (k.clone(), *v)).collect();
        items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        items.truncate(n);
        items
    }
}

/// One `--where key=value` equality filter. The key is a dotted path.
#[derive(Debug, Clone)]
pub struct WhereFilter {
    pub path: Vec<String>,
    pub expected: String,
}

impl WhereFilter {
    pub fn parse(spec: &str) -> Result<WhereFilter, String> {
        let (key, value) = spec
            .split_once('=')
            .ok_or_else(|| format!("--where expects key=value, got `{spec}`"))?;
        if key.is_empty() {
            return Err(format!("--where key is empty in `{spec}`"));
        }
        Ok(WhereFilter {
            path: split_path(key),
            expected: value.to_string(),
        })
    }

    /// Strings compare directly; numbers and booleans compare by their
    /// canonical rendering (`200`, `true`). Anything else never matches.
    pub fn matches(&self, record: &Value) -> bool {
        match get_path(record, &self.path) {
            Some(Value::String(s)) => s == &self.expected,
            Some(Value::Number(n)) => n.to_string() == self.expected,
            Some(Value::Bool(b)) => b.to_string() == self.expected,
            _ => false,
        }
    }
}

/// What to compute: numeric fields, top-value fields, and filters.
#[derive(Debug, Default, Clone)]
pub struct Config {
    pub numeric_fields: Vec<String>,
    pub top_fields: Vec<String>,
    pub filters: Vec<WhereFilter>,
}

#[derive(Debug, Clone)]
pub struct FieldReport {
    pub name: String,
    pub missing: u64,
    pub non_numeric: u64,
    pub stats: Option<Stats>,
}

#[derive(Debug, Clone)]
pub struct TopReport {
    pub name: String,
    pub missing: u64,
    pub non_string: u64,
    pub distinct: usize,
    pub top: Vec<(String, u64)>,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub total_lines: u64,
    pub blank_lines: u64,
    pub malformed_lines: u64,
    pub records: u64,
    pub filtered_out: u64,
    pub matched: u64,
    pub fields: Vec<FieldReport>,
    pub tops: Vec<TopReport>,
}

/// Stream `reader` line by line and build the report.
///
/// Lines are read as bytes and parsed with `serde_json::from_slice`, so a
/// line with invalid UTF-8 counts as malformed instead of aborting the
/// run. Blank lines are counted separately from malformed ones.
pub fn analyze<R: BufRead>(mut reader: R, config: &Config) -> io::Result<Report> {
    let field_paths: Vec<Vec<String>> =
        config.numeric_fields.iter().map(|f| split_path(f)).collect();
    let top_paths: Vec<Vec<String>> =
        config.top_fields.iter().map(|f| split_path(f)).collect();
    let mut numeric: Vec<NumericAccumulator> = config
        .numeric_fields
        .iter()
        .map(|_| NumericAccumulator::new())
        .collect();
    let mut tops: Vec<TopAccumulator> = config
        .top_fields
        .iter()
        .map(|_| TopAccumulator::new())
        .collect();
    let mut report = Report::default();
    let mut buf: Vec<u8> = Vec::new();
    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        report.total_lines += 1;
        let line = trim_ascii(&buf);
        if line.is_empty() {
            report.blank_lines += 1;
            continue;
        }
        let value: Value = match serde_json::from_slice(line) {
            Ok(v) => v,
            Err(_) => {
                report.malformed_lines += 1;
                continue;
            }
        };
        report.records += 1;
        if !config.filters.iter().all(|f| f.matches(&value)) {
            report.filtered_out += 1;
            continue;
        }
        report.matched += 1;
        for (acc, path) in numeric.iter_mut().zip(&field_paths) {
            acc.observe(get_path(&value, path));
        }
        for (acc, path) in tops.iter_mut().zip(&top_paths) {
            acc.observe(get_path(&value, path));
        }
    }
    report.fields = config
        .numeric_fields
        .iter()
        .zip(numeric)
        .map(|(name, mut acc)| FieldReport {
            name: name.clone(),
            missing: acc.missing,
            non_numeric: acc.non_numeric,
            stats: acc.finalize(),
        })
        .collect();
    report.tops = config
        .top_fields
        .iter()
        .zip(tops)
        .map(|(name, acc)| TopReport {
            name: name.clone(),
            missing: acc.missing,
            non_string: acc.non_string,
            distinct: acc.distinct(),
            top: acc.top(10),
        })
        .collect();
    Ok(report)
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    &bytes[start..end]
}

/// Machine-readable form of the report (the `--json` output). Fields with
/// no numeric observations report `count: 0` and `null` statistics.
pub fn to_json(report: &Report) -> Value {
    let fields: Vec<Value> = report
        .fields
        .iter()
        .map(|f| match &f.stats {
            Some(s) => json!({
                "field": f.name,
                "count": s.count,
                "min": s.min,
                "max": s.max,
                "sum": s.sum,
                "mean": s.mean,
                "p50": s.p50,
                "p95": s.p95,
                "p99": s.p99,
                "missing": f.missing,
                "non_numeric": f.non_numeric,
            }),
            None => json!({
                "field": f.name,
                "count": 0,
                "min": Value::Null,
                "max": Value::Null,
                "sum": Value::Null,
                "mean": Value::Null,
                "p50": Value::Null,
                "p95": Value::Null,
                "p99": Value::Null,
                "missing": f.missing,
                "non_numeric": f.non_numeric,
            }),
        })
        .collect();
    let tops: Vec<Value> = report
        .tops
        .iter()
        .map(|t| {
            json!({
                "field": t.name,
                "missing": t.missing,
                "non_string": t.non_string,
                "distinct": t.distinct,
                "top": t.top.iter().map(|(v, c)| json!({"value": v, "count": c})).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "total_lines": report.total_lines,
        "blank_lines": report.blank_lines,
        "malformed_lines": report.malformed_lines,
        "records": report.records,
        "filtered_out": report.filtered_out,
        "matched": report.matched,
        "fields": fields,
        "tops": tops,
    })
}

/// Format a number for the human table: up to 4 decimals, trailing zeros
/// trimmed, integers shown plain.
fn fmt_num(v: f64) -> String {
    if v == 0.0 {
        return "0".to_string();
    }
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

/// Human-readable table form of the report.
pub fn format_human(report: &Report) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "lines: {} (blank {}, malformed {})\n",
        report.total_lines, report.blank_lines, report.malformed_lines
    ));
    out.push_str(&format!(
        "records: {}, matched: {}, filtered out: {}\n",
        report.records, report.matched, report.filtered_out
    ));
    if !report.fields.is_empty() {
        out.push_str("\nnumeric fields:\n");
        let header = [
            "field", "count", "min", "mean", "p50", "p95", "p99", "max", "sum", "missing",
            "non-numeric",
        ];
        let mut rows: Vec<Vec<String>> = vec![header.iter().map(|h| h.to_string()).collect()];
        for f in &report.fields {
            let row = match &f.stats {
                Some(s) => vec![
                    f.name.clone(),
                    s.count.to_string(),
                    fmt_num(s.min),
                    fmt_num(s.mean),
                    fmt_num(s.p50),
                    fmt_num(s.p95),
                    fmt_num(s.p99),
                    fmt_num(s.max),
                    fmt_num(s.sum),
                    f.missing.to_string(),
                    f.non_numeric.to_string(),
                ],
                None => vec![
                    f.name.clone(),
                    "0".to_string(),
                    "-".to_string(),
                    "-".to_string(),
                    "-".to_string(),
                    "-".to_string(),
                    "-".to_string(),
                    "-".to_string(),
                    "-".to_string(),
                    f.missing.to_string(),
                    f.non_numeric.to_string(),
                ],
            };
            rows.push(row);
        }
        let widths: Vec<usize> = (0..header.len())
            .map(|c| rows.iter().map(|r| r[c].len()).max().unwrap_or(0))
            .collect();
        for row in &rows {
            let cells: Vec<String> = row
                .iter()
                .enumerate()
                .map(|(c, cell)| {
                    if c == 0 {
                        format!("{cell:<width$}", width = widths[c])
                    } else {
                        format!("{cell:>width$}", width = widths[c])
                    }
                })
                .collect();
            out.push_str(&cells.join("  "));
            out.push('\n');
        }
    }
    for t in &report.tops {
        out.push_str(&format!(
            "\ntop values for {} (top 10 of {} distinct; missing {}, non-string {}):\n",
            t.name, t.distinct, t.missing, t.non_string
        ));
        for (value, count) in &t.top {
            out.push_str(&format!("  {count:>10}  {value}\n"));
        }
    }
    out
}
