//! UUID generation and inspection from scratch (RFC 9562), std only.
//!
//! What is here:
//! - Strict parsing of the canonical 36-character form
//!   (`xxxxxxxx-xxxx-Vxxx-Wxxx-xxxxxxxxxxxx`): exact length, hyphens at
//!   offsets 8/13/18/23, hex digits elsewhere (either case; formatting is
//!   always lowercase), version nibble 1..=8 at offset 14, RFC variant
//!   (`10xx`) at offset 19. The nil UUID (all zero) and max UUID (all
//!   `f`) are the two RFC 9562 exceptions and are accepted as-is. Every
//!   rejection names the exact 0-based byte offset of the problem.
//! - Generation: v4 (122 random bits) and v7 (48-bit Unix millisecond
//!   timestamp, 12-bit counter, 62 random bits). Randomness comes from
//!   `/dev/urandom`, read in 8 KiB blocks. Generation is therefore
//!   Unix-only; parsing/formatting/inspection are portable.
//! - v7 monotonicity within one [`Generator`]: the 12-bit `rand_a` field
//!   is a counter seeded randomly at each new millisecond and incremented
//!   for every further UUID in the same millisecond, so UUIDs from one
//!   generator are strictly increasing as byte strings (and as canonical
//!   text) even if the wall clock steps backwards — the timestamp is
//!   clamped to the last millisecond used. If the counter would overflow
//!   within one millisecond, generation waits for the next millisecond
//!   instead of borrowing a future timestamp, so the embedded timestamp
//!   is never ahead of the wall clock at generation time (a backwards
//!   clock step can still leave it ahead of the *new* wall time until
//!   the clock catches up). There is no cross-process guarantee: two
//!   generators in the same millisecond interleave by their random
//!   counter seeds and `rand_b` bits.
//! - Inspection: version, variant, and timestamps — v7 Unix
//!   milliseconds, v1/v6 Gregorian 100 ns ticks (since 1582-10-15)
//!   converted to Unix milliseconds, plus v1/v6 clock sequence and node.
//!
//! No external crates, no `unsafe`.

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 100 ns ticks between 1582-10-15T00:00:00Z (Gregorian epoch, v1/v6)
/// and 1970-01-01T00:00:00Z (Unix epoch).
const GREGORIAN_TO_UNIX_100NS: u64 = 122_192_928_000_000_000;

/// A 128-bit UUID. Ordering is byte order, which for v7 is also
/// time order and matches canonical-text order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Uuid(pub [u8; 16]);

/// The variant field (top bits of byte 8), RFC 9562 section 4.1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    /// `0xxx` — reserved for NCS compatibility (includes the nil UUID).
    Ncs,
    /// `10xx` — the RFC 9562 variant; the only one strict parsing
    /// accepts outside the nil/max exceptions.
    Rfc9562,
    /// `110x` — reserved for Microsoft compatibility.
    Microsoft,
    /// `111x` — reserved for future definition (includes the max UUID).
    Future,
}

impl Variant {
    /// Human-readable name, worded to line up with Python's
    /// `uuid.UUID.variant` strings where they overlap.
    pub fn describe(self) -> &'static str {
        match self {
            Variant::Ncs => "reserved for NCS compatibility (0xxx)",
            Variant::Rfc9562 => "specified in RFC 9562 (10xx)",
            Variant::Microsoft => "reserved for Microsoft compatibility (110x)",
            Variant::Future => "reserved for future definition (111x)",
        }
    }
}

/// Why strict parsing rejected an input, with the exact byte offset.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ParseErrorKind {
    /// Input was not exactly 36 bytes. Offset is where it ended (too
    /// short) or 36 (too long, i.e. the first extra byte).
    InvalidLength { actual: usize },
    /// A non-hyphen byte where a hyphen belongs (offset 8, 13, 18 or 23).
    ExpectedHyphen,
    /// A non-hex byte where a hex digit belongs.
    InvalidHex,
    /// Version nibble outside 1..=8 (offset 14), nil/max excepted.
    InvalidVersion(u8),
    /// Variant bits not `10xx` (offset 19), nil/max excepted. Carries
    /// the offending hex nibble.
    InvalidVariant(u8),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ParseError {
    /// 0-based byte offset of the problem in the input.
    pub offset: usize,
    pub kind: ParseErrorKind,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            ParseErrorKind::InvalidLength { actual } => write!(
                f,
                "invalid length {actual} (expected 36) at offset {}",
                self.offset
            ),
            ParseErrorKind::ExpectedHyphen => {
                write!(f, "expected '-' at offset {}", self.offset)
            }
            ParseErrorKind::InvalidHex => {
                write!(f, "invalid hex digit at offset {}", self.offset)
            }
            ParseErrorKind::InvalidVersion(v) => write!(
                f,
                "invalid version {v} at offset {} (expected 1-8)",
                self.offset
            ),
            ParseErrorKind::InvalidVariant(n) => write!(
                f,
                "invalid variant nibble {n:x} at offset {} (expected 8, 9, a or b)",
                self.offset
            ),
        }
    }
}

impl std::error::Error for ParseError {}

const HEX_VAL: [i8; 256] = {
    let mut table = [-1i8; 256];
    let mut i = 0u8;
    while i < 10 {
        table[(b'0' + i) as usize] = i as i8;
        i += 1;
    }
    let mut i = 0u8;
    while i < 6 {
        table[(b'a' + i) as usize] = 10 + i as i8;
        table[(b'A' + i) as usize] = 10 + i as i8;
        i += 1;
    }
    table
};

const HEX_CHARS: &[u8; 16] = b"0123456789abcdef";

impl Uuid {
    pub const NIL: Uuid = Uuid([0; 16]);
    pub const MAX: Uuid = Uuid([0xff; 16]);

    pub fn from_bytes(bytes: [u8; 16]) -> Uuid {
        Uuid(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    pub fn is_nil(&self) -> bool {
        self.0 == [0; 16]
    }

    pub fn is_max(&self) -> bool {
        self.0 == [0xff; 16]
    }

    /// Strictly parse the canonical 36-byte form. See the crate docs
    /// for the exact rules. Checks run left to right: length first,
    /// then hyphen/hex shape, then version (offset 14), then variant
    /// (offset 19).
    pub fn parse(input: &str) -> Result<Uuid, ParseError> {
        Self::parse_bytes(input.as_bytes())
    }

    pub fn parse_bytes(input: &[u8]) -> Result<Uuid, ParseError> {
        if input.len() != 36 {
            return Err(ParseError {
                offset: input.len().min(36),
                kind: ParseErrorKind::InvalidLength {
                    actual: input.len(),
                },
            });
        }
        let mut bytes = [0u8; 16];
        let mut nibble_idx = 0usize;
        for (offset, &b) in input.iter().enumerate() {
            if matches!(offset, 8 | 13 | 18 | 23) {
                if b != b'-' {
                    return Err(ParseError {
                        offset,
                        kind: ParseErrorKind::ExpectedHyphen,
                    });
                }
                continue;
            }
            let v = HEX_VAL[b as usize];
            if v < 0 {
                return Err(ParseError {
                    offset,
                    kind: ParseErrorKind::InvalidHex,
                });
            }
            if nibble_idx % 2 == 0 {
                bytes[nibble_idx / 2] = (v as u8) << 4;
            } else {
                bytes[nibble_idx / 2] |= v as u8;
            }
            nibble_idx += 1;
        }
        let uuid = Uuid(bytes);
        if uuid.is_nil() || uuid.is_max() {
            return Ok(uuid);
        }
        let version = bytes[6] >> 4;
        if !(1..=8).contains(&version) {
            return Err(ParseError {
                offset: 14,
                kind: ParseErrorKind::InvalidVersion(version),
            });
        }
        let variant_nibble = bytes[8] >> 4;
        if !(0x8..=0xb).contains(&variant_nibble) {
            return Err(ParseError {
                offset: 19,
                kind: ParseErrorKind::InvalidVariant(variant_nibble),
            });
        }
        Ok(uuid)
    }

    /// Write the canonical lowercase form into a 36-byte buffer.
    pub fn write_canonical(&self, out: &mut [u8; 36]) {
        let mut pos = 0usize;
        for (i, &byte) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                out[pos] = b'-';
                pos += 1;
            }
            out[pos] = HEX_CHARS[(byte >> 4) as usize];
            out[pos + 1] = HEX_CHARS[(byte & 0x0f) as usize];
            pos += 2;
        }
        debug_assert_eq!(pos, 36);
    }

    /// The version nibble, or `None` for the nil/max UUIDs and for
    /// non-RFC variants (where the nibble has no version meaning).
    /// Mirrors Python's `uuid.UUID.version`.
    pub fn version(&self) -> Option<u8> {
        if self.is_nil() || self.is_max() || self.variant() != Variant::Rfc9562 {
            None
        } else {
            Some(self.0[6] >> 4)
        }
    }

    pub fn variant(&self) -> Variant {
        match self.0[8] >> 5 {
            0b000..=0b011 => Variant::Ncs,
            0b100..=0b101 => Variant::Rfc9562,
            0b110 => Variant::Microsoft,
            _ => Variant::Future,
        }
    }

    /// v7 only: the 48-bit Unix millisecond timestamp.
    pub fn unix_ts_ms(&self) -> Option<u64> {
        if self.version() != Some(7) {
            return None;
        }
        let b = &self.0;
        Some(
            ((b[0] as u64) << 40)
                | ((b[1] as u64) << 32)
                | ((b[2] as u64) << 24)
                | ((b[3] as u64) << 16)
                | ((b[4] as u64) << 8)
                | b[5] as u64,
        )
    }

    /// v1/v6 only: Gregorian timestamp in 100 ns ticks since
    /// 1582-10-15T00:00:00Z. v1 stores it low/mid/high; v6 stores it
    /// most-significant-first so byte order is time order.
    pub fn gregorian_100ns(&self) -> Option<u64> {
        let b = &self.0;
        match self.version()? {
            1 => {
                let low = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64;
                let mid = u16::from_be_bytes([b[4], b[5]]) as u64;
                let high = (u16::from_be_bytes([b[6], b[7]]) & 0x0fff) as u64;
                Some((high << 48) | (mid << 32) | low)
            }
            6 => {
                let high48 = ((b[0] as u64) << 40)
                    | ((b[1] as u64) << 32)
                    | ((b[2] as u64) << 24)
                    | ((b[3] as u64) << 16)
                    | ((b[4] as u64) << 8)
                    | b[5] as u64;
                let low12 = (u16::from_be_bytes([b[6], b[7]]) & 0x0fff) as u64;
                Some((high48 << 12) | low12)
            }
            _ => None,
        }
    }

    /// Unix milliseconds for the timestamped versions this tool can
    /// read: v7 directly, v1/v6 by converting Gregorian ticks
    /// (truncating sub-millisecond ticks; negative before 1970).
    /// `None` for other versions.
    pub fn timestamp_unix_ms(&self) -> Option<i64> {
        match self.version()? {
            7 => self.unix_ts_ms().map(|ms| ms as i64),
            1 | 6 => {
                let ticks = self.gregorian_100ns()? as i128;
                let unix_100ns = ticks - GREGORIAN_TO_UNIX_100NS as i128;
                Some(unix_100ns.div_euclid(10_000) as i64)
            }
            _ => None,
        }
    }

    /// v1/v6 only: the 14-bit clock sequence.
    pub fn clock_seq(&self) -> Option<u16> {
        match self.version()? {
            1 | 6 => Some(u16::from_be_bytes([self.0[8], self.0[9]]) & 0x3fff),
            _ => None,
        }
    }

    /// v1/v6 only: the 48-bit node field.
    pub fn node(&self) -> Option<u64> {
        match self.version()? {
            1 | 6 => {
                let b = &self.0;
                Some(
                    ((b[10] as u64) << 40)
                        | ((b[11] as u64) << 32)
                        | ((b[12] as u64) << 24)
                        | ((b[13] as u64) << 16)
                        | ((b[14] as u64) << 8)
                        | b[15] as u64,
                )
            }
            _ => None,
        }
    }

    /// Build a v4 UUID from 16 random bytes, setting version/variant.
    pub fn new_v4_from_random(mut bytes: [u8; 16]) -> Uuid {
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Uuid(bytes)
    }

    /// Build a v7 UUID from its fields: 48-bit Unix ms, 12-bit
    /// `rand_a` (the counter in this implementation), 62-bit `rand_b`.
    /// Excess bits in each field are masked off.
    pub fn new_v7_from_parts(unix_ts_ms: u64, rand_a: u16, rand_b: u64) -> Uuid {
        let ts = unix_ts_ms & 0xffff_ffff_ffff;
        let mut b = [0u8; 16];
        b[0] = (ts >> 40) as u8;
        b[1] = (ts >> 32) as u8;
        b[2] = (ts >> 24) as u8;
        b[3] = (ts >> 16) as u8;
        b[4] = (ts >> 8) as u8;
        b[5] = ts as u8;
        let a = rand_a & 0x0fff;
        b[6] = 0x70 | (a >> 8) as u8;
        b[7] = a as u8;
        let r = rand_b & 0x3fff_ffff_ffff_ffff;
        b[8] = 0x80 | (r >> 56) as u8;
        b[9] = (r >> 48) as u8;
        b[10] = (r >> 40) as u8;
        b[11] = (r >> 32) as u8;
        b[12] = (r >> 24) as u8;
        b[13] = (r >> 16) as u8;
        b[14] = (r >> 8) as u8;
        b[15] = r as u8;
        Uuid(b)
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut buf = [0u8; 36];
        self.write_canonical(&mut buf);
        // Canonical form is ASCII by construction.
        f.write_str(std::str::from_utf8(&buf).expect("canonical UUID is ASCII"))
    }
}

impl fmt::Debug for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Uuid({self})")
    }
}

impl std::str::FromStr for Uuid {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse(s)
    }
}

/// Format Unix milliseconds as ISO 8601 UTC with millisecond
/// precision: `2022-02-22T19:22:22.000Z`. Handles negative values
/// (pre-1970 v1 timestamps) and years outside 0..=9999 by printing the
/// year unpadded beyond four digits.
pub fn format_iso8601_utc(unix_ms: i64) -> String {
    let days = unix_ms.div_euclid(86_400_000);
    let day_ms = unix_ms.rem_euclid(86_400_000);
    let (hour, rem) = (day_ms / 3_600_000, day_ms % 3_600_000);
    let (minute, rem) = (rem / 60_000, rem % 60_000);
    let (second, millis) = (rem / 1_000, rem % 1_000);
    // Civil-from-days (Howard Hinnant's algorithm), days since 1970-01-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if month <= 2 { y + 1 } else { y };
    if (0..=9999).contains(&year) {
        format!(
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z"
        )
    } else {
        format!(
            "{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z"
        )
    }
}

/// Pure v7 monotonic-counter state (RFC 9562 section 6.2, fixed-length
/// counter seeded randomly per millisecond). Separated from the clock
/// and randomness so the guarantees are unit-testable with injected
/// time. See the crate docs for exactly what is and is not guaranteed.
#[derive(Clone, Debug, Default)]
pub struct V7State {
    last_ms: Option<u64>,
    counter: u16, // 12 bits used
}

/// The counter is exhausted for the current millisecond; the caller
/// must wait until the wall clock passes `last_ms` and retry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CounterExhausted {
    pub last_ms: u64,
}

impl V7State {
    pub fn new() -> V7State {
        V7State::default()
    }

    /// Next `(unix_ts_ms, rand_a)` pair. `seed` is called only when
    /// `now_ms` advances past the last millisecond used, to seed the
    /// counter for the new millisecond (only its low 12 bits are used).
    /// A `now_ms` at or before the last millisecond increments the
    /// counter instead — this is what makes the sequence strictly
    /// increasing even under a backwards clock step.
    pub fn try_next(
        &mut self,
        now_ms: u64,
        seed: impl FnOnce() -> u16,
    ) -> Result<(u64, u16), CounterExhausted> {
        match self.last_ms {
            Some(last) if now_ms <= last => {
                if self.counter >= 0x0fff {
                    return Err(CounterExhausted { last_ms: last });
                }
                self.counter += 1;
                Ok((last, self.counter))
            }
            _ => {
                self.last_ms = Some(now_ms);
                self.counter = seed() & 0x0fff;
                Ok((now_ms, self.counter))
            }
        }
    }
}

/// UUID generator backed by `/dev/urandom`, buffered in 8 KiB blocks
/// so generating a batch is not a syscall per UUID. One generator owns
/// one v7 counter state; the monotonicity guarantee is per generator.
pub struct Generator {
    source: File,
    buffer: [u8; 8192],
    pos: usize,
    v7: V7State,
}

impl Generator {
    pub fn new() -> io::Result<Generator> {
        Ok(Generator {
            source: File::open("/dev/urandom")?,
            buffer: [0; 8192],
            pos: 8192, // force refill on first use
            v7: V7State::new(),
        })
    }

    fn fill_random(&mut self, out: &mut [u8]) -> io::Result<()> {
        let mut done = 0;
        while done < out.len() {
            if self.pos >= self.buffer.len() {
                self.source.read_exact(&mut self.buffer)?;
                self.pos = 0;
            }
            let take = (self.buffer.len() - self.pos).min(out.len() - done);
            out[done..done + take].copy_from_slice(&self.buffer[self.pos..self.pos + take]);
            self.pos += take;
            done += take;
        }
        Ok(())
    }

    fn random_u16(&mut self) -> io::Result<u16> {
        let mut b = [0u8; 2];
        self.fill_random(&mut b)?;
        Ok(u16::from_be_bytes(b))
    }

    pub fn next_v4(&mut self) -> io::Result<Uuid> {
        let mut bytes = [0u8; 16];
        self.fill_random(&mut bytes)?;
        Ok(Uuid::new_v4_from_random(bytes))
    }

    pub fn next_v7(&mut self) -> io::Result<Uuid> {
        loop {
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            if now_ms >> 48 != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "system time beyond the 48-bit v7 timestamp range",
                ));
            }
            // Only a new millisecond consumes seed bytes; draw them
            // before advancing the state so an I/O error cannot leave
            // the counter half-seeded.
            let seed = match self.v7.last_ms {
                Some(last) if now_ms <= last => 0,
                _ => self.random_u16()?,
            };
            match self.v7.try_next(now_ms, || seed) {
                Ok((ts, counter)) => {
                    let mut rand_b_bytes = [0u8; 8];
                    self.fill_random(&mut rand_b_bytes)?;
                    let rand_b = u64::from_be_bytes(rand_b_bytes);
                    return Ok(Uuid::new_v7_from_parts(ts, counter, rand_b));
                }
                Err(_) => {
                    // Counter exhausted this millisecond: wait for the
                    // next one rather than borrowing a future timestamp.
                    std::thread::sleep(Duration::from_micros(100));
                }
            }
        }
    }
}
