//! Flatten nested JSON to dotted-path `key=value` lines.
//!
//! Hand-written recursive-descent parser, std only, no serde and no DOM:
//! leaves are written to the output as they are parsed, so memory is the
//! input bytes (held whole — it is one JSON document), one path buffer,
//! one string-decode scratch buffer, and the caller's output buffer.
//! Nothing is retained per leaf or per node.
//!
//! Semantics (pinned by tests):
//! - Objects join keys with `.`; arrays use dotted decimal indices:
//!   `{"a":{"b":[1,2]}}` flattens to `a.b.0=1`, `a.b.1=2`.
//! - String values are emitted JSON-quoted and canonically escaped, so
//!   `"123"`, `123`, `"null"` and `null` stay distinguishable. `\uXXXX`
//!   escapes (including surrogate pairs) are decoded, then re-encoded
//!   minimally: only `"`, `\` and control characters are escaped, other
//!   Unicode is emitted as literal UTF-8.
//! - Numbers are emitted as their exact literal text from the input
//!   (`1.0`, `1e2`, `-0`, and integers beyond f64/i64 precision survive
//!   unchanged); they are validated against the JSON number grammar but
//!   never converted to a float.
//! - `true`, `false` and `null` are emitted as-is.
//! - An empty object/array is a leaf: `a={}` / `a=[]`. Without this, empty
//!   containers would vanish from the output entirely.
//! - A root scalar is emitted as just its value (`42`, `"hi"`); a root
//!   array's elements are `0=...`, `1=...`; a root empty container is
//!   `{}` / `[]`.
//! - Duplicate keys are all emitted, in input order — there is no map to
//!   collapse them into.
//! - Keys are escaped in the path so paths stay unambiguous: `\` -> `\\`,
//!   `.` -> `\.`, `=` -> `\=`, newline/CR/tab -> `\n`/`\r`/`\t`, other
//!   control characters -> `\u00XX`. Ordinary keys pass through unchanged.
//! - Nesting deeper than [`MAX_DEPTH`] values is a clean parse error,
//!   never a stack overflow.

use std::fmt;
use std::io::{self, Write};

/// Maximum value nesting depth. The root value is depth 1, its children
/// depth 2, and so on; a value at depth `MAX_DEPTH + 1` is an error.
pub const MAX_DEPTH: usize = 512;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub bytes_in: u64,
    /// Lines emitted: scalar leaves plus empty containers.
    pub leaves: u64,
    /// Deepest value nesting seen (root = 1; 0 for no value, which only
    /// happens on an error path).
    pub max_depth: u64,
    pub objects: u64,
    pub arrays: u64,
    pub strings: u64,
    pub numbers: u64,
    pub bools: u64,
    pub nulls: u64,
}

#[derive(Debug)]
pub enum Error {
    /// Invalid JSON. `offset` is the byte offset into the input where the
    /// problem was detected.
    Parse { offset: usize, message: String },
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Parse { offset, message } => {
                write!(f, "parse error at byte {offset}: {message}")
            }
            Error::Io(e) => write!(f, "write error: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Parse { .. } => None,
            Error::Io(e) => Some(e),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

type Result<T> = std::result::Result<T, Error>;

fn parse_err(offset: usize, message: impl Into<String>) -> Error {
    Error::Parse { offset, message: message.into() }
}

/// Flatten one JSON document from `input`, writing one `path=value` line
/// per leaf to `out` as leaves are parsed. On a parse error, leaves
/// already written stay written (streaming output may be partial).
pub fn flatten<W: Write>(input: &[u8], out: &mut W) -> Result<Stats> {
    let mut parser = Parser {
        input,
        pos: 0,
        stats: Stats { bytes_in: input.len() as u64, ..Stats::default() },
        path: Vec::new(),
        scratch: Vec::new(),
        encoded: Vec::new(),
    };
    parser.skip_ws();
    parser.parse_value(1, false, out)?;
    parser.skip_ws();
    if parser.pos != input.len() {
        return Err(parse_err(parser.pos, "trailing characters after JSON value"));
    }
    Ok(parser.stats)
}

struct Parser<'a> {
    input: &'a [u8],
    pos: usize,
    stats: Stats,
    /// Current dotted path, built by appending a segment before recursing
    /// into a child and truncating back afterwards.
    path: Vec<u8>,
    /// Reused buffer for decoding strings that contain escapes.
    scratch: Vec<u8>,
    /// Reused buffer for re-encoding a decoded string value.
    encoded: Vec<u8>,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.input.len()
            && matches!(self.input[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    /// Parse one value. `depth` is this value's nesting depth (root = 1);
    /// `has_path` says whether `self.path` names this value (false only
    /// for the root, whose scalar/empty form has no `path=` prefix).
    fn parse_value<W: Write>(&mut self, depth: usize, has_path: bool, out: &mut W) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(parse_err(
                self.pos,
                format!("maximum nesting depth {MAX_DEPTH} exceeded"),
            ));
        }
        if depth as u64 > self.stats.max_depth {
            self.stats.max_depth = depth as u64;
        }
        match self.peek() {
            None => Err(parse_err(self.pos, "unexpected end of input, expected a value")),
            Some(b'{') => self.parse_object(depth, has_path, out),
            Some(b'[') => self.parse_array(depth, has_path, out),
            Some(b'"') => {
                self.stats.strings += 1;
                self.parse_string_and_emit(has_path, out)
            }
            Some(b't') => {
                self.parse_literal(b"true")?;
                self.stats.bools += 1;
                emit_leaf(&mut self.stats, &self.path, has_path, b"true", out)
            }
            Some(b'f') => {
                self.parse_literal(b"false")?;
                self.stats.bools += 1;
                emit_leaf(&mut self.stats, &self.path, has_path, b"false", out)
            }
            Some(b'n') => {
                self.parse_literal(b"null")?;
                self.stats.nulls += 1;
                emit_leaf(&mut self.stats, &self.path, has_path, b"null", out)
            }
            Some(b'-' | b'0'..=b'9') => {
                let literal = self.parse_number()?;
                self.stats.numbers += 1;
                emit_leaf(&mut self.stats, &self.path, has_path, literal, out)
            }
            Some(b) => Err(parse_err(
                self.pos,
                format!("unexpected character {:?}, expected a value", b as char),
            )),
        }
    }

    fn parse_object<W: Write>(&mut self, depth: usize, has_path: bool, out: &mut W) -> Result<()> {
        self.stats.objects += 1;
        self.pos += 1; // '{'
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return emit_leaf(&mut self.stats, &self.path, has_path, b"{}", out);
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(parse_err(self.pos, "expected a string object key"));
            }
            let saved = self.path.len();
            if has_path {
                self.path.push(b'.');
            }
            self.parse_key_into_path()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(parse_err(self.pos, "expected ':' after object key"));
            }
            self.pos += 1;
            self.skip_ws();
            self.parse_value(depth + 1, true, out)?;
            self.path.truncate(saved);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => return Err(parse_err(self.pos, "expected ',' or '}' in object")),
            }
        }
    }

    fn parse_array<W: Write>(&mut self, depth: usize, has_path: bool, out: &mut W) -> Result<()> {
        self.stats.arrays += 1;
        self.pos += 1; // '['
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return emit_leaf(&mut self.stats, &self.path, has_path, b"[]", out);
        }
        let mut index: usize = 0;
        loop {
            let saved = self.path.len();
            if has_path {
                self.path.push(b'.');
            }
            push_decimal(&mut self.path, index);
            self.skip_ws();
            self.parse_value(depth + 1, true, out)?;
            self.path.truncate(saved);
            index += 1;
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => return Err(parse_err(self.pos, "expected ',' or ']' in array")),
            }
        }
    }

    fn parse_literal(&mut self, literal: &[u8]) -> Result<()> {
        if self.input[self.pos..].starts_with(literal) {
            self.pos += literal.len();
            Ok(())
        } else {
            Err(parse_err(
                self.pos,
                format!("invalid literal, expected {}", String::from_utf8_lossy(literal)),
            ))
        }
    }

    /// Validate the JSON number grammar and return the literal slice,
    /// unconverted: `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`.
    fn parse_number(&mut self) -> Result<&'a [u8]> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(parse_err(self.pos, "leading zero in number"));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(parse_err(self.pos, "expected a digit in number")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(parse_err(self.pos, "expected a digit after '.' in number"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(parse_err(self.pos, "expected a digit in number exponent"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(&self.input[start..self.pos])
    }

    /// Scan a string starting at the opening quote. Returns the inner
    /// (still-escaped) byte range and whether it contains any escape.
    /// Validates: closing quote present, no unescaped control characters,
    /// and the raw bytes are valid UTF-8. Escape *validity* is checked
    /// when decoding (every escaped string is decoded before use).
    fn scan_string(&mut self) -> Result<(usize, usize, bool)> {
        debug_assert_eq!(self.peek(), Some(b'"'));
        let inner_start = self.pos + 1;
        let mut i = inner_start;
        let mut has_escape = false;
        let mut has_non_ascii = false;
        loop {
            match self.input.get(i) {
                None => return Err(parse_err(self.input.len(), "unterminated string")),
                Some(b'"') => break,
                Some(b'\\') => {
                    has_escape = true;
                    i += 2; // skip the escaped byte; decode validates it
                }
                Some(&b) if b < 0x20 => {
                    return Err(parse_err(i, "unescaped control character in string"));
                }
                Some(&b) => {
                    if b >= 0x80 {
                        has_non_ascii = true;
                    }
                    i += 1;
                }
            }
        }
        if has_non_ascii {
            if let Err(e) = std::str::from_utf8(&self.input[inner_start..i]) {
                return Err(parse_err(
                    inner_start + e.valid_up_to(),
                    "invalid UTF-8 in string",
                ));
            }
        }
        self.pos = i + 1;
        Ok((inner_start, i, has_escape))
    }

    /// Parse a string value and emit it in canonical JSON-quoted form.
    /// Fast path: no escapes means the input slice (quotes included) is
    /// already canonical, so it is written as-is with no allocation.
    fn parse_string_and_emit<W: Write>(&mut self, has_path: bool, out: &mut W) -> Result<()> {
        let quote_start = self.pos;
        let (start, end, has_escape) = self.scan_string()?;
        if !has_escape {
            let literal = &self.input[quote_start..end + 1];
            return emit_leaf(&mut self.stats, &self.path, has_path, literal, out);
        }
        self.decode_string(start, end)?;
        self.encoded.clear();
        self.encoded.push(b'"');
        for &b in &self.scratch {
            match b {
                b'"' => self.encoded.extend_from_slice(b"\\\""),
                b'\\' => self.encoded.extend_from_slice(b"\\\\"),
                0x08 => self.encoded.extend_from_slice(b"\\b"),
                0x0c => self.encoded.extend_from_slice(b"\\f"),
                b'\n' => self.encoded.extend_from_slice(b"\\n"),
                b'\r' => self.encoded.extend_from_slice(b"\\r"),
                b'\t' => self.encoded.extend_from_slice(b"\\t"),
                b if b < 0x20 => {
                    self.encoded.extend_from_slice(format!("\\u{b:04x}").as_bytes());
                }
                b => self.encoded.push(b),
            }
        }
        self.encoded.push(b'"');
        emit_leaf(&mut self.stats, &self.path, has_path, &self.encoded, out)
    }

    /// Parse an object key and append it to the current path, escaped so
    /// the dotted path stays unambiguous (see module docs).
    fn parse_key_into_path(&mut self) -> Result<()> {
        let (start, end, has_escape) = self.scan_string()?;
        if has_escape {
            self.decode_string(start, end)?;
            push_escaped_key(&mut self.path, &self.scratch);
        } else {
            push_escaped_key(&mut self.path, &self.input[start..end]);
        }
        Ok(())
    }

    /// Decode the escaped inner bytes of a string into `self.scratch`,
    /// validating every escape. `\uXXXX` surrogate pairs are combined;
    /// a lone surrogate (high not followed by a low, or a bare low) is
    /// an error.
    fn decode_string(&mut self, start: usize, end: usize) -> Result<()> {
        self.scratch.clear();
        let inner = &self.input[start..end];
        let mut i = 0;
        while i < inner.len() {
            if inner[i] != b'\\' {
                self.scratch.push(inner[i]);
                i += 1;
                continue;
            }
            let esc_offset = start + i;
            i += 1;
            let esc = *inner
                .get(i)
                .ok_or_else(|| parse_err(esc_offset, "unterminated escape in string"))?;
            i += 1;
            match esc {
                b'"' => self.scratch.push(b'"'),
                b'\\' => self.scratch.push(b'\\'),
                b'/' => self.scratch.push(b'/'),
                b'b' => self.scratch.push(0x08),
                b'f' => self.scratch.push(0x0c),
                b'n' => self.scratch.push(b'\n'),
                b'r' => self.scratch.push(b'\r'),
                b't' => self.scratch.push(b'\t'),
                b'u' => {
                    let unit = parse_hex4(inner, &mut i, start)?;
                    let ch = if (0xD800..0xDC00).contains(&unit) {
                        // High surrogate: must be followed by \uDC00-\uDFFF.
                        if inner.get(i) == Some(&b'\\') && inner.get(i + 1) == Some(&b'u') {
                            i += 2;
                            let low = parse_hex4(inner, &mut i, start)?;
                            if !(0xDC00..0xE000).contains(&low) {
                                return Err(parse_err(
                                    esc_offset,
                                    "high surrogate not followed by a low surrogate",
                                ));
                            }
                            let c = 0x10000
                                + (((unit - 0xD800) as u32) << 10)
                                + (low - 0xDC00) as u32;
                            char::from_u32(c).expect("surrogate pair is a valid char")
                        } else {
                            return Err(parse_err(esc_offset, "lone high surrogate in string"));
                        }
                    } else if (0xDC00..0xE000).contains(&unit) {
                        return Err(parse_err(esc_offset, "lone low surrogate in string"));
                    } else {
                        char::from_u32(unit as u32).expect("non-surrogate BMP unit is a char")
                    };
                    let mut buf = [0u8; 4];
                    self.scratch.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                _ => {
                    return Err(parse_err(
                        esc_offset,
                        format!("invalid escape \\{} in string", esc as char),
                    ));
                }
            }
        }
        Ok(())
    }

}

fn emit_leaf<W: Write>(
    stats: &mut Stats,
    path: &[u8],
    has_path: bool,
    value: &[u8],
    out: &mut W,
) -> Result<()> {
    if has_path {
        out.write_all(path)?;
        out.write_all(b"=")?;
    }
    out.write_all(value)?;
    out.write_all(b"\n")?;
    stats.leaves += 1;
    Ok(())
}

fn parse_hex4(inner: &[u8], i: &mut usize, base: usize) -> Result<u16> {
    let mut value: u16 = 0;
    for _ in 0..4 {
        let digit = inner
            .get(*i)
            .ok_or_else(|| parse_err(base + *i, "truncated \\u escape in string"))?;
        let nibble = match digit {
            b'0'..=b'9' => digit - b'0',
            b'a'..=b'f' => digit - b'a' + 10,
            b'A'..=b'F' => digit - b'A' + 10,
            _ => return Err(parse_err(base + *i, "invalid hex digit in \\u escape")),
        };
        value = (value << 4) | nibble as u16;
        *i += 1;
    }
    Ok(value)
}

fn push_escaped_key(path: &mut Vec<u8>, key: &[u8]) {
    for &b in key {
        match b {
            b'\\' => path.extend_from_slice(b"\\\\"),
            b'.' => path.extend_from_slice(b"\\."),
            b'=' => path.extend_from_slice(b"\\="),
            b'\n' => path.extend_from_slice(b"\\n"),
            b'\r' => path.extend_from_slice(b"\\r"),
            b'\t' => path.extend_from_slice(b"\\t"),
            b if b < 0x20 => path.extend_from_slice(format!("\\u{b:04x}").as_bytes()),
            b => path.push(b),
        }
    }
}

fn push_decimal(buf: &mut Vec<u8>, mut n: usize) {
    if n == 0 {
        buf.push(b'0');
        return;
    }
    let start = buf.len();
    while n > 0 {
        buf.push(b'0' + (n % 10) as u8);
        n /= 10;
    }
    buf[start..].reverse();
}
