//! Streaming line deduplication preserving first-occurrence order —
//! `awk '!seen[$0]++'` as a fast, byte-oriented tool.
//!
//! Semantics, pinned by tests:
//! - Input is bytes, not text. Lines are split on `\n`; a `\r` immediately
//!   before the `\n` (CRLF) is part of the terminator, not the line.
//!   Invalid UTF-8 passes through untouched.
//! - A final line without a trailing newline is still a line. Empty input
//!   has zero lines; a lone `\n` is one empty line. Empty lines deduplicate
//!   like any other line.
//! - Output writes each unique line's original bytes (first occurrence,
//!   exactly as read, minus terminator) followed by `\n`. CRLF input is
//!   therefore normalized to LF, and a missing final newline is added.
//! - `--ignore-case` folds ASCII A-Z only, for comparison; non-ASCII bytes
//!   compare literally (no Unicode case folding — this is a byte tool).
//! - `--trim` normalizes whitespace for comparison: leading/trailing
//!   space/tab removed, internal space/tab runs collapsed to one space.
//!   The emitted line is still the original first occurrence.
//! - `--count` prefixes each unique line with `<count>\t`. Counts are only
//!   known at EOF, so count mode buffers the unique lines and emits them
//!   in first-occurrence order at the end instead of streaming.
//!
//! Memory grows with the number of *unique* lines (one map entry per
//! distinct comparison key), never with total input size. Hash collisions
//! cannot cause a wrong answer: the map compares full keys; a collision
//! only costs time.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::io::{self, BufRead, Write};

/// FxHash-style hasher (the rotate-multiply scheme rustc uses for its own
/// hash maps), implemented here to stay std-only. The default SipHash is
/// DoS-resistant but several times slower on short keys; this tool hashes
/// the user's own local input, so speed wins. Not suitable for
/// attacker-controlled keys in a network service.
#[derive(Default)]
pub struct FxHasher {
    hash: u64,
}

const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

impl FxHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(SEED);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            self.add(u64::from_le_bytes(bytes[..8].try_into().unwrap()));
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            self.add(u32::from_le_bytes(bytes[..4].try_into().unwrap()) as u64);
            bytes = &bytes[4..];
        }
        for &b in bytes {
            self.add(b as u64);
        }
    }

    #[inline]
    fn write_u8(&mut self, n: u8) {
        self.add(n as u64);
    }

    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }
}

type FxBuildHasher = BuildHasherDefault<FxHasher>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// Prefix each unique line with `<count>\t` (buffers until EOF).
    pub count: bool,
    /// ASCII case-insensitive comparison.
    pub ignore_case: bool,
    /// Whitespace-normalized comparison (trim ends, collapse runs).
    pub trim: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub lines_in: u64,
    pub unique: u64,
    pub duplicates_removed: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// Build the comparison key for a line under the given options.
/// Returns `None` when the line itself is the key (no normalization),
/// so the common path allocates nothing per duplicate line.
fn normalized_key(line: &[u8], opts: &Options) -> Option<Vec<u8>> {
    if !opts.ignore_case && !opts.trim {
        return None;
    }
    let mut key = Vec::with_capacity(line.len());
    if opts.trim {
        let mut pending_space = false;
        let mut started = false;
        for &b in line {
            if b == b' ' || b == b'\t' {
                if started {
                    pending_space = true;
                }
            } else {
                if pending_space {
                    key.push(b' ');
                    pending_space = false;
                }
                started = true;
                key.push(if opts.ignore_case {
                    b.to_ascii_lowercase()
                } else {
                    b
                });
            }
        }
    } else {
        // ignore_case only
        key.extend(line.iter().map(|b| b.to_ascii_lowercase()));
    }
    Some(key)
}

/// Deduplicate lines from `reader` into `writer`, first occurrence wins.
/// Returns run statistics. The writer is flushed before returning.
pub fn dedup<R: BufRead, W: Write>(
    mut reader: R,
    mut writer: W,
    opts: &Options,
) -> io::Result<Stats> {
    let mut stats = Stats::default();
    // Comparison key -> occurrence count.
    let mut seen: HashMap<Box<[u8]>, u64, FxBuildHasher> = HashMap::default();
    // Count mode only: original first-occurrence lines, in order.
    let mut order: Vec<Box<[u8]>> = Vec::new();

    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        stats.lines_in += 1;
        stats.bytes_in += n as u64;

        // Strip terminator: \n, then \r if it preceded it (CRLF).
        let mut line: &[u8] = &buf;
        if line.last() == Some(&b'\n') {
            line = &line[..line.len() - 1];
            if line.last() == Some(&b'\r') {
                line = &line[..line.len() - 1];
            }
        }

        let owned_key = normalized_key(line, opts);
        let key: &[u8] = owned_key.as_deref().unwrap_or(line);

        if let Some(count) = seen.get_mut(key) {
            *count += 1;
            stats.duplicates_removed += 1;
            continue;
        }
        seen.insert(key.into(), 1);
        stats.unique += 1;

        if opts.count {
            order.push(line.into());
        } else {
            writer.write_all(line)?;
            writer.write_all(b"\n")?;
            stats.bytes_out += line.len() as u64 + 1;
        }
    }

    if opts.count {
        let mut num_buf = [0u8; 24];
        for original in &order {
            let owned_key = normalized_key(original, opts);
            let key: &[u8] = owned_key.as_deref().unwrap_or(original);
            let count = seen[key];
            let num = write_u64(&mut num_buf, count);
            writer.write_all(num)?;
            writer.write_all(b"\t")?;
            writer.write_all(original)?;
            writer.write_all(b"\n")?;
            stats.bytes_out += num.len() as u64 + 1 + original.len() as u64 + 1;
        }
    }

    writer.flush()?;
    Ok(stats)
}

/// Format `n` as decimal into the tail of `buf`, returning the slice used.
fn write_u64(buf: &mut [u8; 24], mut n: u64) -> &[u8] {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    &buf[i..]
}
