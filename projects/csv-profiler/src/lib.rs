//! Streaming CSV profiling: per-column types, null rates, numeric
//! statistics, exact distinct counts, and top values.
//!
//! The parser is hand-rolled (std only) and works on bytes in chunks, so
//! the file is never loaded whole and quoted fields may contain commas
//! and newlines. The one deliberate memory cost is exact distinct counts:
//! each column keeps a frequency map of its distinct values, which also
//! yields the top-5 list. See the project README for the tradeoff.

use std::collections::HashMap;
use std::fmt;
use std::io::{self, Read};

// ---------------------------------------------------------------------------
// CSV parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// At the first byte of a field: a `"` here opens a quoted field.
    FieldStart,
    /// Inside an unquoted field.
    Unquoted,
    /// Inside a quoted field.
    Quoted,
    /// Saw a `"` inside a quoted field: the next byte decides whether it
    /// was an escaped quote (`""`) or the closing quote.
    QuoteInQuoted,
}

/// Streaming CSV record reader over any `Read` source.
///
/// Grammar (RFC 4180, lenient where noted):
/// - fields are separated by `,`; records end at CRLF, LF, or CR;
/// - a field starting with `"` is quoted: commas and newlines inside are
///   literal, `""` is an escaped quote;
/// - lenient: characters after a closing quote, before the next comma or
///   record end, are appended to the field (`"ab"cd` reads as `abcd`);
/// - lenient: a quote in the middle of an unquoted field is literal;
/// - lenient: an unterminated quote at EOF closes the field as-is;
/// - a UTF-8 BOM at the very start of the stream is stripped;
/// - field bytes are converted with `String::from_utf8_lossy`, so invalid
///   UTF-8 becomes U+FFFD instead of failing the run.
///
/// A completely empty line yields a one-field record (`[""]`); the
/// profiler counts those as blank lines.
pub struct CsvReader<R: Read> {
    inner: R,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    bom_checked: bool,
}

impl<R: Read> CsvReader<R> {
    pub fn new(inner: R) -> Self {
        CsvReader {
            inner,
            buf: Vec::with_capacity(64 * 1024),
            pos: 0,
            eof: false,
            bom_checked: false,
        }
    }

    fn fill(&mut self) -> io::Result<()> {
        if self.eof {
            return Ok(());
        }
        self.buf.clear();
        self.pos = 0;
        self.buf.resize(64 * 1024, 0);
        let n = self.inner.read(&mut self.buf)?;
        self.buf.truncate(n);
        if n == 0 {
            self.eof = true;
        }
        if !self.bom_checked {
            self.bom_checked = true;
            if self.buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
                self.pos = 3;
            }
        }
        Ok(())
    }

    /// Read the next record, or `None` at end of input.
    pub fn next_record(&mut self) -> io::Result<Option<Vec<String>>> {
        let mut fields: Vec<Vec<u8>> = Vec::new();
        let mut field: Vec<u8> = Vec::new();
        let mut state = State::FieldStart;
        // True once any byte belonging to this record has been consumed,
        // so a trailing newline does not produce a phantom record.
        let mut started = false;

        loop {
            if self.pos >= self.buf.len() {
                if self.eof {
                    if !started {
                        return Ok(None);
                    }
                    fields.push(field);
                    return Ok(Some(finish_record(fields)));
                }
                self.fill()?;
                continue;
            }
            let b = self.buf[self.pos];
            self.pos += 1;

            match state {
                State::FieldStart => match b {
                    b'"' => {
                        started = true;
                        state = State::Quoted;
                    }
                    b',' => {
                        started = true;
                        fields.push(std::mem::take(&mut field));
                    }
                    b'\n' => {
                        fields.push(field);
                        return Ok(Some(finish_record(fields)));
                    }
                    b'\r' => {
                        fields.push(field);
                        self.skip_lf_after_cr()?;
                        return Ok(Some(finish_record(fields)));
                    }
                    _ => {
                        started = true;
                        field.push(b);
                        state = State::Unquoted;
                    }
                },
                State::Unquoted => match b {
                    b',' => {
                        fields.push(std::mem::take(&mut field));
                        state = State::FieldStart;
                    }
                    b'\n' => {
                        fields.push(field);
                        return Ok(Some(finish_record(fields)));
                    }
                    b'\r' => {
                        fields.push(field);
                        self.skip_lf_after_cr()?;
                        return Ok(Some(finish_record(fields)));
                    }
                    _ => field.push(b),
                },
                State::Quoted => match b {
                    b'"' => state = State::QuoteInQuoted,
                    _ => field.push(b),
                },
                State::QuoteInQuoted => match b {
                    b'"' => {
                        field.push(b'"');
                        state = State::Quoted;
                    }
                    b',' => {
                        fields.push(std::mem::take(&mut field));
                        state = State::FieldStart;
                    }
                    b'\n' => {
                        fields.push(field);
                        return Ok(Some(finish_record(fields)));
                    }
                    b'\r' => {
                        fields.push(field);
                        self.skip_lf_after_cr()?;
                        return Ok(Some(finish_record(fields)));
                    }
                    // Lenient: junk after the closing quote joins the field.
                    _ => {
                        field.push(b);
                        state = State::Unquoted;
                    }
                },
            }
        }
    }

    fn skip_lf_after_cr(&mut self) -> io::Result<()> {
        if self.pos >= self.buf.len() && !self.eof {
            self.fill()?;
        }
        if self.pos < self.buf.len() && self.buf[self.pos] == b'\n' {
            self.pos += 1;
        }
        Ok(())
    }
}

fn finish_record(fields: Vec<Vec<u8>>) -> Vec<String> {
    fields
        .into_iter()
        .map(|f| String::from_utf8_lossy(&f).into_owned())
        .collect()
}

// ---------------------------------------------------------------------------
// Type inference
// ---------------------------------------------------------------------------

/// The inferred kind of a single non-empty value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    Integer,
    Float,
    Boolean,
    Str,
}

/// The inferred type of a whole column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    Integer,
    Float,
    Boolean,
    Str,
    Mixed,
}

impl ColumnType {
    pub fn as_str(&self) -> &'static str {
        match self {
            ColumnType::Integer => "integer",
            ColumnType::Float => "float",
            ColumnType::Boolean => "boolean",
            ColumnType::Str => "string",
            ColumnType::Mixed => "mixed",
        }
    }
}

impl fmt::Display for ColumnType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

fn is_integer(s: &str) -> bool {
    let bytes = s.as_bytes();
    let start = if matches!(bytes.first(), Some(b'+') | Some(b'-')) {
        1
    } else {
        0
    };
    start < bytes.len() && bytes[start..].iter().all(|b| b.is_ascii_digit())
}

/// Decimal float: digits with a `.` and/or an exponent. Pure digit strings
/// are integers (handled first); `inf`/`NaN` spellings are strings here,
/// not numbers.
fn is_float(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    if matches!(bytes.first(), Some(b'+') | Some(b'-')) {
        i = 1;
    }
    let mut digits_before = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        digits_before += 1;
    }
    let mut has_dot = false;
    let mut digits_after = 0;
    if i < bytes.len() && bytes[i] == b'.' {
        has_dot = true;
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            digits_after += 1;
        }
    }
    if digits_before == 0 && digits_after == 0 {
        return false;
    }
    let mut has_exp = false;
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        has_exp = true;
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let mut exp_digits = 0;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            exp_digits += 1;
        }
        if exp_digits == 0 {
            return false;
        }
    }
    i == bytes.len() && (has_dot || has_exp)
}

/// Classify one non-empty value. No trimming: `" 42"` is a string.
pub fn classify(s: &str) -> ValueKind {
    if is_integer(s) {
        ValueKind::Integer
    } else if is_float(s) {
        ValueKind::Float
    } else if s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("false") {
        ValueKind::Boolean
    } else {
        ValueKind::Str
    }
}

// ---------------------------------------------------------------------------
// Profiling
// ---------------------------------------------------------------------------

/// Numeric summary over a column's integer/float values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumericStats {
    pub count: usize,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
}

/// One column's profile.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnProfile {
    pub name: String,
    /// Data rows seen (same for every column; kept per column for output).
    pub rows: usize,
    /// Rows where the field was empty (or padded from a short ragged row).
    pub empty: usize,
    pub empty_rate: f64,
    pub col_type: ColumnType,
    /// Present when the column has at least one numeric value.
    pub numeric: Option<NumericStats>,
    /// Exact count of distinct non-empty values.
    pub distinct: usize,
    /// Top 5 non-empty values: count descending, ties by value ascending.
    pub top: Vec<(String, usize)>,
    /// Min/max length over non-empty values, in Unicode scalar values.
    pub min_len: Option<usize>,
    pub max_len: Option<usize>,
}

/// The full profile of one CSV input.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub rows: usize,
    pub blank_lines: usize,
    /// Rows with fewer fields than the header (padded with empties).
    pub ragged_short: usize,
    /// Rows with more fields than the header (extras ignored).
    pub ragged_long: usize,
    pub columns: Vec<ColumnProfile>,
}

struct ColumnAcc {
    name: String,
    empty: usize,
    seen_integer: bool,
    seen_float: bool,
    seen_boolean: bool,
    seen_string: bool,
    num_count: usize,
    num_sum: f64,
    num_min: f64,
    num_max: f64,
    freq: HashMap<String, usize>,
    min_len: Option<usize>,
    max_len: Option<usize>,
}

impl ColumnAcc {
    fn new(name: String) -> Self {
        ColumnAcc {
            name,
            empty: 0,
            seen_integer: false,
            seen_float: false,
            seen_boolean: false,
            seen_string: false,
            num_count: 0,
            num_sum: 0.0,
            num_min: f64::INFINITY,
            num_max: f64::NEG_INFINITY,
            freq: HashMap::new(),
            min_len: None,
            max_len: None,
        }
    }

    fn add(&mut self, value: &str) {
        if value.is_empty() {
            self.empty += 1;
            return;
        }
        match classify(value) {
            ValueKind::Integer => {
                self.seen_integer = true;
                self.add_numeric(value);
            }
            ValueKind::Float => {
                self.seen_float = true;
                self.add_numeric(value);
            }
            ValueKind::Boolean => self.seen_boolean = true,
            ValueKind::Str => self.seen_string = true,
        }
        // get_mut first: entry() would allocate a String for every value,
        // including the overwhelmingly common already-seen case.
        match self.freq.get_mut(value) {
            Some(count) => *count += 1,
            None => {
                self.freq.insert(value.to_string(), 1);
            }
        }
        let len = value.chars().count();
        self.min_len = Some(self.min_len.map_or(len, |m| m.min(len)));
        self.max_len = Some(self.max_len.map_or(len, |m| m.max(len)));
    }

    fn add_numeric(&mut self, value: &str) {
        // classify() has already validated the shape, so this parse can
        // only fail on overflow to infinity for absurd exponents.
        if let Ok(v) = value.parse::<f64>() {
            self.num_count += 1;
            self.num_sum += v;
            if v < self.num_min {
                self.num_min = v;
            }
            if v > self.num_max {
                self.num_max = v;
            }
        }
    }

    fn finish(self, rows: usize) -> ColumnProfile {
        let col_type = match (
            self.seen_integer,
            self.seen_float,
            self.seen_boolean,
            self.seen_string,
        ) {
            (true, false, false, false) => ColumnType::Integer,
            // Integers widen to float: a column of 1, 2.5, 3 is numeric.
            (_, true, false, false) => ColumnType::Float,
            (false, false, true, false) => ColumnType::Boolean,
            (false, false, false, true) => ColumnType::Str,
            // No non-empty values at all: report string (vacuous).
            (false, false, false, false) => ColumnType::Str,
            _ => ColumnType::Mixed,
        };
        let numeric = if self.num_count > 0 {
            Some(NumericStats {
                count: self.num_count,
                min: self.num_min,
                max: self.num_max,
                mean: self.num_sum / self.num_count as f64,
            })
        } else {
            None
        };
        let mut top: Vec<(String, usize)> = self.freq.into_iter().collect();
        let distinct = top.len();
        top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top.truncate(5);
        ColumnProfile {
            name: self.name,
            rows,
            empty: self.empty,
            empty_rate: if rows > 0 {
                self.empty as f64 / rows as f64
            } else {
                0.0
            },
            col_type,
            numeric,
            distinct,
            top,
            min_len: self.min_len,
            max_len: self.max_len,
        }
    }
}

/// Errors that stop a profile run. Ragged rows and blank lines are not
/// errors; they are counted in the report.
#[derive(Debug)]
pub enum ProfileError {
    Io(io::Error),
    /// No header row: the input was empty (or only blank lines).
    Empty,
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProfileError::Io(e) => write!(f, "{e}"),
            ProfileError::Empty => write!(f, "empty input: no header row"),
        }
    }
}

impl std::error::Error for ProfileError {}

impl From<io::Error> for ProfileError {
    fn from(e: io::Error) -> Self {
        ProfileError::Io(e)
    }
}

/// Profile a CSV stream. The first non-blank record is the header.
/// Duplicate header names are kept as separate columns, in order.
pub fn profile<R: Read>(reader: R) -> Result<Profile, ProfileError> {
    let mut csv = CsvReader::new(reader);
    let mut blank_lines = 0usize;

    let header = loop {
        match csv.next_record()? {
            None => return Err(ProfileError::Empty),
            Some(rec) if is_blank(&rec) => blank_lines += 1,
            Some(rec) => break rec,
        }
    };

    let mut accs: Vec<ColumnAcc> = header.into_iter().map(ColumnAcc::new).collect();
    let ncols = accs.len();
    let mut rows = 0usize;
    let mut ragged_short = 0usize;
    let mut ragged_long = 0usize;

    while let Some(rec) = csv.next_record()? {
        if is_blank(&rec) {
            blank_lines += 1;
            continue;
        }
        rows += 1;
        if rec.len() < ncols {
            ragged_short += 1;
        } else if rec.len() > ncols {
            ragged_long += 1;
        }
        for (i, acc) in accs.iter_mut().enumerate() {
            acc.add(rec.get(i).map(|s| s.as_str()).unwrap_or(""));
        }
    }

    Ok(Profile {
        rows,
        blank_lines,
        ragged_short,
        ragged_long,
        columns: accs.into_iter().map(|a| a.finish(rows)).collect(),
    })
}

fn is_blank(rec: &[String]) -> bool {
    rec.len() == 1 && rec[0].is_empty()
}

// ---------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------

fn fmt_num(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Human-readable report.
pub fn format_human(p: &Profile) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "rows: {} (blank lines {}, ragged short {}, ragged long {})\n",
        p.rows, p.blank_lines, p.ragged_short, p.ragged_long
    ));
    out.push_str(&format!("columns: {}\n", p.columns.len()));
    for c in &p.columns {
        out.push_str(&format!(
            "\n{} [{}]\n",
            if c.name.is_empty() { "(unnamed)" } else { &c.name },
            c.col_type
        ));
        out.push_str(&format!(
            "  rows {}  empty {} ({:.1}%)  distinct {}\n",
            c.rows,
            c.empty,
            c.empty_rate * 100.0,
            c.distinct
        ));
        if let Some(n) = &c.numeric {
            out.push_str(&format!(
                "  numeric: count {}  min {}  max {}  mean {}\n",
                n.count,
                fmt_num(n.min),
                fmt_num(n.max),
                fmt_num(n.mean)
            ));
        }
        if let (Some(lo), Some(hi)) = (c.min_len, c.max_len) {
            out.push_str(&format!("  length: min {lo}  max {hi}\n"));
        }
        if !c.top.is_empty() {
            out.push_str("  top values:\n");
            for (value, count) in &c.top {
                out.push_str(&format!("    {count:>8}  {value}\n"));
            }
        }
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

fn json_num(v: f64) -> String {
    if v.is_finite() {
        // Rust's Display for f64 round-trips and never uses exponents for
        // the magnitudes CSV stats produce; keep full precision.
        format!("{v}")
    } else {
        "null".to_string()
    }
}

/// Machine-readable JSON report (hand-rolled; std only).
pub fn to_json(p: &Profile) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!(
        "  \"rows\": {},\n  \"blank_lines\": {},\n  \"ragged_short\": {},\n  \"ragged_long\": {},\n  \"columns\": [\n",
        p.rows, p.blank_lines, p.ragged_short, p.ragged_long
    ));
    for (i, c) in p.columns.iter().enumerate() {
        out.push_str("    {\n");
        out.push_str(&format!(
            "      \"name\": \"{}\",\n      \"rows\": {},\n      \"empty\": {},\n      \"empty_rate\": {},\n      \"type\": \"{}\",\n",
            json_escape(&c.name),
            c.rows,
            c.empty,
            json_num(c.empty_rate),
            c.col_type.as_str()
        ));
        match &c.numeric {
            Some(n) => out.push_str(&format!(
                "      \"numeric\": {{\"count\": {}, \"min\": {}, \"max\": {}, \"mean\": {}}},\n",
                n.count,
                json_num(n.min),
                json_num(n.max),
                json_num(n.mean)
            )),
            None => out.push_str("      \"numeric\": null,\n"),
        }
        out.push_str(&format!("      \"distinct\": {},\n", c.distinct));
        out.push_str("      \"top\": [");
        for (j, (value, count)) in c.top.iter().enumerate() {
            if j > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!(
                "{{\"value\": \"{}\", \"count\": {}}}",
                json_escape(value),
                count
            ));
        }
        out.push_str("],\n");
        let min_len = c.min_len.map_or("null".to_string(), |v| v.to_string());
        let max_len = c.max_len.map_or("null".to_string(), |v| v.to_string());
        out.push_str(&format!(
            "      \"min_len\": {min_len},\n      \"max_len\": {max_len}\n"
        ));
        out.push_str(if i + 1 < p.columns.len() {
            "    },\n"
        } else {
            "    }\n"
        });
    }
    out.push_str("  ]\n}\n");
    out
}
