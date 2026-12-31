//! Base64 (RFC 4648) implemented from scratch in pure std Rust — no
//! external crates, no `unsafe`.
//!
//! Two alphabets (standard `+/` and URL-safe `-_`, both with `=`
//! padding), one-shot helpers, and streaming encode/decode that never
//! load the whole input: chunk boundaries are invisible, padding is
//! emitted only at the very end of the stream, and decode is strict —
//! invalid characters, misplaced or missing padding, data after
//! padding, and non-canonical trailing bits are all errors with the
//! input offset named. Line breaks (`\n`, `\r`) are accepted on decode
//! as framing, since wrapped output has to decode; spaces and tabs are
//! rejected unless the caller explicitly opts into ignoring whitespace.

use std::fmt;
use std::io::{self, Read, Write};

/// Which 64-character alphabet to use. Both use `=` padding; padding is
/// never omitted (unlike some URL-safe variants in the wild).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alphabet {
    /// RFC 4648 section 4: `A-Za-z0-9+/`.
    Standard,
    /// RFC 4648 section 5: `A-Za-z0-9-_`.
    UrlSafe,
}

impl Alphabet {
    fn chars(self) -> &'static [u8; 64] {
        match self {
            Alphabet::Standard => b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/",
            Alphabet::UrlSafe => b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_",
        }
    }

    /// 12-bit index -> the two output characters for those 12 bits.
    /// Encoding three bytes is then two table lookups instead of four.
    fn pair_table(self) -> &'static [[u8; 2]; 4096] {
        match self {
            Alphabet::Standard => &PAIRS_STANDARD,
            Alphabet::UrlSafe => &PAIRS_URL_SAFE,
        }
    }

    /// Byte -> 6-bit value, or 0xFF for "not in this alphabet".
    fn value_table(self) -> &'static [u8; 256] {
        match self {
            Alphabet::Standard => &VALUES_STANDARD,
            Alphabet::UrlSafe => &VALUES_URL_SAFE,
        }
    }
}

const fn build_pairs(alphabet: &[u8; 64]) -> [[u8; 2]; 4096] {
    let mut table = [[0u8; 2]; 4096];
    let mut i = 0;
    while i < 4096 {
        table[i] = [alphabet[i >> 6], alphabet[i & 0x3f]];
        i += 1;
    }
    table
}

const fn build_values(alphabet: &[u8; 64]) -> [u8; 256] {
    let mut table = [0xffu8; 256];
    let mut i = 0;
    while i < 64 {
        table[alphabet[i] as usize] = i as u8;
        i += 1;
    }
    table
}

const PAIRS_STANDARD: [[u8; 2]; 4096] =
    build_pairs(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/");
const PAIRS_URL_SAFE: [[u8; 2]; 4096] =
    build_pairs(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_");
const VALUES_STANDARD: [u8; 256] =
    build_values(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/");
const VALUES_URL_SAFE: [u8; 256] =
    build_values(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_");

/// Options for encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodeOptions {
    pub alphabet: Alphabet,
    /// Wrap output lines at this many columns. `None` or `Some(0)`
    /// means no wrapping and no trailing newline. The default,
    /// `Some(76)`, matches coreutils `base64`: lines of at most 76
    /// columns, each terminated by `\n` (empty input produces empty
    /// output, no lone newline).
    pub wrap: Option<usize>,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        EncodeOptions {
            alphabet: Alphabet::Standard,
            wrap: Some(76),
        }
    }
}

/// Options for decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeOptions {
    pub alphabet: Alphabet,
    /// Also ignore spaces and tabs anywhere in the input. Off by
    /// default: strict decode accepts only alphabet characters, `=`
    /// padding, and line breaks (`\n`, `\r`) as framing.
    pub ignore_whitespace: bool,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        DecodeOptions {
            alphabet: Alphabet::Standard,
            ignore_whitespace: false,
        }
    }
}

/// Why a decode failed. Positions are 0-based byte offsets into the
/// input stream, counting every byte read (line breaks included), so
/// they point at the offending byte in the original file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// A byte that is not in the alphabet (and not padding, a line
    /// break, or — in whitespace-tolerant mode — a space or tab).
    InvalidByte { byte: u8, position: u64 },
    /// `=` where padding cannot go: at the start of a group, as the
    /// second character, or a single `=` followed by data instead of
    /// the second `=` a two-character group needs.
    InvalidPadding { position: u64 },
    /// Alphabet data after a padded final group. Padding ends the
    /// stream; anything but line breaks (or ignored whitespace) after
    /// it is an error.
    DataAfterPadding { position: u64 },
    /// The unused low bits of the last data character before padding
    /// are not zero (e.g. `Zh==` instead of `Zg==` for `f`). Encoders
    /// never produce this; strict decode rejects it rather than
    /// silently accepting two spellings of the same bytes.
    NonCanonical { position: u64 },
    /// Input ended mid-group: `pending` data characters (1–3) with no
    /// padding. Unpadded input is rejected, not guessed at.
    Truncated { pending: usize },
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            DecodeError::InvalidByte { byte, position } => {
                if byte.is_ascii_graphic() {
                    write!(
                        f,
                        "invalid character {:?} at input offset {position}",
                        byte as char
                    )
                } else {
                    write!(f, "invalid byte 0x{byte:02x} at input offset {position}")
                }
            }
            DecodeError::InvalidPadding { position } => {
                write!(f, "misplaced padding at input offset {position}")
            }
            DecodeError::DataAfterPadding { position } => {
                write!(f, "data after padding at input offset {position}")
            }
            DecodeError::NonCanonical { position } => write!(
                f,
                "non-canonical encoding: unused trailing bits not zero \
                 in character at input offset {position}"
            ),
            DecodeError::Truncated { pending } => write!(
                f,
                "truncated input: {pending} data character(s) at end \
                 without padding"
            ),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Failure of a streaming decode: either the input was not valid
/// Base64, or reading/writing failed.
#[derive(Debug)]
pub enum StreamError {
    Decode(DecodeError),
    Io(io::Error),
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StreamError::Decode(err) => write!(f, "{err}"),
            StreamError::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for StreamError {}

impl From<io::Error> for StreamError {
    fn from(err: io::Error) -> Self {
        StreamError::Io(err)
    }
}

impl From<DecodeError> for StreamError {
    fn from(err: DecodeError) -> Self {
        StreamError::Decode(err)
    }
}

// ---- encoding ---------------------------------------------------------------

/// Encode `input` (length a multiple of 3) into `out`, which must be
/// exactly `input.len() / 3 * 4` bytes. Two 12-bit table lookups per
/// three input bytes.
fn encode_groups(input: &[u8], alphabet: Alphabet, out: &mut [u8]) {
    debug_assert_eq!(input.len() % 3, 0);
    debug_assert_eq!(out.len(), input.len() / 3 * 4);
    let pairs = alphabet.pair_table();
    for (inp, outp) in input.chunks_exact(3).zip(out.chunks_exact_mut(4)) {
        let n = ((inp[0] as u32) << 16) | ((inp[1] as u32) << 8) | inp[2] as u32;
        let hi = pairs[(n >> 12) as usize];
        let lo = pairs[(n & 0xfff) as usize];
        outp[0] = hi[0];
        outp[1] = hi[1];
        outp[2] = lo[0];
        outp[3] = lo[1];
    }
}

/// The final group of a stream: 1 or 2 leftover bytes, padded with
/// `=` to four characters. Returns the four output characters.
fn encode_final_group(leftover: &[u8], alphabet: Alphabet) -> [u8; 4] {
    let chars = alphabet.chars();
    match leftover.len() {
        1 => {
            let b = leftover[0];
            [chars[(b >> 2) as usize], chars[((b & 0x03) << 4) as usize], b'=', b'=']
        }
        2 => {
            let n = ((leftover[0] as u32) << 8) | leftover[1] as u32;
            [
                chars[(n >> 10) as usize],
                chars[((n >> 4) & 0x3f) as usize],
                chars[((n & 0x0f) << 2) as usize],
                b'=',
            ]
        }
        _ => unreachable!("final group is 1 or 2 bytes"),
    }
}

/// One-shot encode with no line wrapping.
pub fn encode(data: &[u8], alphabet: Alphabet) -> String {
    let mut out = vec![0u8; data.len().div_ceil(3) * 4];
    let full = data.len() / 3 * 3;
    encode_groups(&data[..full], alphabet, &mut out[..full / 3 * 4]);
    if full < data.len() {
        let group = encode_final_group(&data[full..], alphabet);
        out[full / 3 * 4..].copy_from_slice(&group);
    }
    // Alphabet and padding are ASCII by construction.
    String::from_utf8(out).expect("base64 output is ASCII")
}

/// One-shot encode honoring `options.wrap` (see [`EncodeOptions`]).
pub fn encode_with_options(data: &[u8], options: EncodeOptions) -> String {
    let mut out = Vec::new();
    encode_stream(data, &mut out, options).expect("writing to a Vec cannot fail");
    String::from_utf8(out).expect("base64 output is ASCII")
}

/// Output side of the streaming encoder: applies line wrapping and
/// buffers encoded text before writing.
struct EncodeSink<W: Write> {
    writer: W,
    alphabet: Alphabet,
    /// Effective wrap width; 0 means no wrapping.
    wrap: usize,
    /// Characters on the current line.
    col: usize,
    /// Whether any character has been emitted (empty input must not
    /// produce a trailing newline).
    emitted_any: bool,
    buf: Vec<u8>,
}

impl<W: Write> EncodeSink<W> {
    fn new(writer: W, options: EncodeOptions) -> Self {
        EncodeSink {
            writer,
            alphabet: options.alphabet,
            wrap: options.wrap.unwrap_or(0),
            col: 0,
            emitted_any: false,
            buf: Vec::with_capacity(256 * 1024),
        }
    }

    fn flush_buf(&mut self) -> io::Result<()> {
        self.writer.write_all(&self.buf)?;
        self.buf.clear();
        Ok(())
    }

    /// Emit already-encoded characters, inserting `\n` whenever a
    /// line fills. Used for the final padded group and for wrap
    /// widths that are not a multiple of 4 (where a group can
    /// straddle a line break, as coreutils allows).
    fn emit_chars(&mut self, chars: &[u8]) -> io::Result<()> {
        if self.wrap == 0 {
            self.buf.extend_from_slice(chars);
            self.emitted_any |= !chars.is_empty();
            return Ok(());
        }
        for &c in chars {
            if self.col == self.wrap {
                self.buf.push(b'\n');
                self.col = 0;
            }
            self.buf.push(c);
            self.col += 1;
            self.emitted_any = true;
        }
        Ok(())
    }

    /// Encode whole 3-byte groups from `input` (length a multiple of
    /// 3) and emit them, wrapping as configured.
    fn emit_groups(&mut self, input: &[u8]) -> io::Result<()> {
        debug_assert_eq!(input.len() % 3, 0);
        if self.wrap == 0 {
            let start = self.buf.len();
            self.buf.resize(start + input.len() / 3 * 4, 0);
            encode_groups(input, self.alphabet, &mut self.buf[start..]);
            self.emitted_any |= !input.is_empty();
        } else if self.wrap % 4 == 0 {
            // Fast wrapped path: whole groups fill whole lines, so
            // encode line-sized segments and drop a newline between.
            let mut rest = input;
            while !rest.is_empty() {
                if self.col == self.wrap {
                    self.buf.push(b'\n');
                    self.col = 0;
                }
                let room_chars = self.wrap - self.col;
                let take = (room_chars / 4 * 3).min(rest.len());
                let start = self.buf.len();
                self.buf.resize(start + take / 3 * 4, 0);
                encode_groups(&rest[..take], self.alphabet, &mut self.buf[start..]);
                self.col += take / 3 * 4;
                self.emitted_any = true;
                rest = &rest[take..];
            }
        } else {
            // Wrap width not a multiple of 4: encode, then insert
            // line breaks character by character.
            let mut encoded = vec![0u8; input.len() / 3 * 4];
            encode_groups(input, self.alphabet, &mut encoded);
            self.emit_chars(&encoded)?;
        }
        if self.buf.len() >= 256 * 1024 {
            self.flush_buf()?;
        }
        Ok(())
    }

    fn finish(mut self) -> io::Result<()> {
        if self.wrap > 0 && self.emitted_any && self.col > 0 {
            self.buf.push(b'\n');
        }
        self.flush_buf()?;
        self.writer.flush()
    }
}

/// Stream-encode everything readable from `reader` into `writer`.
/// Reads in 256 KiB chunks; at most 2 input bytes are ever carried
/// between chunks, so memory is constant in the input size and chunk
/// boundaries (including short reads from pipes) are invisible.
/// Padding is emitted only for the final partial group, if any.
/// Returns the number of input bytes read.
pub fn encode_stream<R: Read, W: Write>(
    mut reader: R,
    writer: W,
    options: EncodeOptions,
) -> io::Result<u64> {
    let mut sink = EncodeSink::new(writer, options);
    let mut read_buf = vec![0u8; 256 * 1024];
    let mut carry = [0u8; 2];
    let mut carry_len = 0usize;
    let mut total_in: u64 = 0;

    loop {
        let n = reader.read(&mut read_buf)?;
        if n == 0 {
            break;
        }
        total_in += n as u64;
        let mut chunk = &read_buf[..n];

        if carry_len > 0 {
            // Top the carried partial group up to 3 bytes first.
            let need = 3 - carry_len;
            if chunk.len() < need {
                carry[carry_len..carry_len + chunk.len()].copy_from_slice(chunk);
                carry_len += chunk.len();
                continue;
            }
            let mut group = [0u8; 3];
            group[..carry_len].copy_from_slice(&carry[..carry_len]);
            group[carry_len..].copy_from_slice(&chunk[..need]);
            sink.emit_groups(&group)?;
            chunk = &chunk[need..];
        }

        let full = chunk.len() / 3 * 3;
        sink.emit_groups(&chunk[..full])?;
        let tail = &chunk[full..];
        carry[..tail.len()].copy_from_slice(tail);
        carry_len = tail.len();
    }

    if carry_len > 0 {
        let group = encode_final_group(&carry[..carry_len], options.alphabet);
        sink.emit_chars(&group)?;
    }
    sink.finish()?;
    Ok(total_in)
}

// ---- decoding ---------------------------------------------------------------

/// Streaming decoder state. Values of the current 4-character group
/// are accumulated in `quad`; `pads` counts `=` seen inside the
/// current group (only ever 1 mid-stream, awaiting the second `=` of
/// a two-character final group); `finished` latches once a padded
/// group completes.
struct Decoder {
    options: DecodeOptions,
    quad: [u8; 4],
    quad_positions: [u64; 4],
    quad_len: usize,
    pads: usize,
    finished: bool,
    /// Bytes consumed so far; the position of the next byte.
    offset: u64,
}

impl Decoder {
    fn new(options: DecodeOptions) -> Self {
        Decoder {
            options,
            quad: [0; 4],
            quad_positions: [0; 4],
            quad_len: 0,
            pads: 0,
            finished: false,
            offset: 0,
        }
    }

    /// Feed one byte; decoded bytes (0–3) are appended to `out`.
    fn feed(&mut self, byte: u8, out: &mut Vec<u8>) -> Result<(), DecodeError> {
        let position = self.offset;
        self.offset += 1;

        // Line breaks are framing, accepted anywhere (wrapped output
        // must decode). Spaces/tabs only when explicitly opted in.
        if byte == b'\n' || byte == b'\r' {
            return Ok(());
        }
        if self.options.ignore_whitespace && (byte == b' ' || byte == b'\t') {
            return Ok(());
        }
        if self.finished {
            return Err(DecodeError::DataAfterPadding { position });
        }

        if byte == b'=' {
            return self.feed_padding(position, out);
        }
        if self.pads > 0 {
            // "Zg=A": a single pad inside a group must be followed by
            // the second pad, not data.
            return Err(DecodeError::InvalidPadding { position });
        }
        let value = self.options.alphabet.value_table()[byte as usize];
        if value == 0xff {
            return Err(DecodeError::InvalidByte { byte, position });
        }
        self.quad[self.quad_len] = value;
        self.quad_positions[self.quad_len] = position;
        self.quad_len += 1;
        if self.quad_len == 4 {
            let n = ((self.quad[0] as u32) << 18)
                | ((self.quad[1] as u32) << 12)
                | ((self.quad[2] as u32) << 6)
                | self.quad[3] as u32;
            out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8]);
            self.quad_len = 0;
        }
        Ok(())
    }

    fn feed_padding(&mut self, position: u64, out: &mut Vec<u8>) -> Result<(), DecodeError> {
        match (self.quad_len, self.pads) {
            // Two data chars + first '=': wait for the second '='.
            (2, 0) => {
                self.pads = 1;
                Ok(())
            }
            // Two data chars + '==': one output byte. The second
            // character's low 4 bits are unused and must be zero.
            (2, 1) => {
                if self.quad[1] & 0x0f != 0 {
                    return Err(DecodeError::NonCanonical {
                        position: self.quad_positions[1],
                    });
                }
                let n = ((self.quad[0] as u32) << 6) | self.quad[1] as u32;
                out.push((n >> 4) as u8);
                self.quad_len = 0;
                self.pads = 0;
                self.finished = true;
                Ok(())
            }
            // Three data chars + '=': two output bytes. The third
            // character's low 2 bits are unused and must be zero.
            (3, 0) => {
                if self.quad[2] & 0x03 != 0 {
                    return Err(DecodeError::NonCanonical {
                        position: self.quad_positions[2],
                    });
                }
                let n = ((self.quad[0] as u32) << 12)
                    | ((self.quad[1] as u32) << 6)
                    | self.quad[2] as u32;
                out.extend_from_slice(&[(n >> 10) as u8, (n >> 2) as u8]);
                self.quad_len = 0;
                self.finished = true;
                Ok(())
            }
            // '=' at group position 0 or 1 can never be right.
            _ => Err(DecodeError::InvalidPadding { position }),
        }
    }

    /// End of input: anything pending is truncated/unpadded input.
    fn finish(&self) -> Result<(), DecodeError> {
        if self.pads > 0 || self.quad_len > 0 {
            // A lone trailing '=' after two chars ("Zg=") is a
            // truncated group of 2 pending characters.
            return Err(DecodeError::Truncated {
                pending: self.quad_len,
            });
        }
        Ok(())
    }
}

/// One-shot strict decode. See [`DecodeOptions`] for what is accepted.
pub fn decode(data: &[u8], options: DecodeOptions) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    let mut decoder = Decoder::new(options);
    for &byte in data {
        decoder.feed(byte, &mut out)?;
    }
    decoder.finish()?;
    Ok(out)
}

/// Stream-decode everything readable from `reader` into `writer`.
/// Reads in 256 KiB chunks; a group split across chunk boundaries —
/// including padding split from its data characters — decodes exactly
/// as if the input were contiguous. Decoded bytes are written as soon
/// as their group completes, so on a decode error the output already
/// written stays written (streaming tools do not roll back); the
/// error names the input offset of the offending byte. Returns the
/// number of input bytes read.
pub fn decode_stream<R: Read, W: Write>(
    mut reader: R,
    mut writer: W,
    options: DecodeOptions,
) -> Result<u64, StreamError> {
    let mut decoder = Decoder::new(options);
    let values = options.alphabet.value_table();
    let mut read_buf = vec![0u8; 256 * 1024];
    let mut out: Vec<u8> = Vec::with_capacity(256 * 1024);

    loop {
        let n = reader.read(&mut read_buf)?;
        if n == 0 {
            break;
        }
        let chunk = &read_buf[..n];
        let mut i = 0;
        while i < chunk.len() {
            // Fast path: at a group boundary with at least 4 bytes
            // left, four alphabet characters decode directly. Any
            // other byte (line break, padding, invalid, whitespace)
            // falls through to the per-byte state machine, which
            // owns all error semantics and positions.
            if decoder.quad_len == 0 && decoder.pads == 0 && !decoder.finished
                && chunk.len() - i >= 4
            {
                let v0 = values[chunk[i] as usize];
                let v1 = values[chunk[i + 1] as usize];
                let v2 = values[chunk[i + 2] as usize];
                let v3 = values[chunk[i + 3] as usize];
                // Valid values are 0..=63 and the invalid marker is
                // 0xFF, so the OR of four values is < 64 exactly
                // when all four bytes are in the alphabet.
                if (v0 | v1 | v2 | v3) < 64 {
                    let n = ((v0 as u32) << 18)
                        | ((v1 as u32) << 12)
                        | ((v2 as u32) << 6)
                        | v3 as u32;
                    out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8]);
                    decoder.offset += 4;
                    i += 4;
                    continue;
                }
            }
            decoder.feed(chunk[i], &mut out)?;
            i += 1;
        }
        if !out.is_empty() {
            writer.write_all(&out)?;
            out.clear();
        }
    }
    decoder.finish()?;
    writer.flush()?;
    Ok(decoder.offset)
}
