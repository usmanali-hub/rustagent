//! Streaming word-frequency counting.
//!
//! A token is a maximal run of ASCII letters and digits (`[A-Za-z0-9]+`),
//! folded to lowercase. Everything else — punctuation, whitespace, and
//! every non-ASCII byte — is a separator. Input is fed in chunks and never
//! held whole; only one entry per distinct token is kept, plus the partial
//! token that may straddle a chunk boundary.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::io::{self, Read};

/// FxHash-style rotate-multiply hasher (~30 lines, std only). The default
/// SipHash is DoS-resistant but several times slower on short keys; this
/// tool hashes the user's own local input. Collisions cannot cause a wrong
/// answer — the map compares full keys — they only cost time.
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

    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }
}

pub type FxBuildHasher = BuildHasherDefault<FxHasher>;

/// Built-in English stopwords, applied only with `--stopwords`.
pub const STOPWORDS: &[&str] = &[
    "a", "about", "above", "after", "again", "against", "all", "am", "an", "and", "any", "are",
    "as", "at", "be", "because", "been", "before", "being", "below", "between", "both", "but",
    "by", "could", "did", "do", "does", "doing", "down", "during", "each", "few", "for", "from",
    "further", "had", "has", "have", "having", "he", "her", "here", "hers", "herself", "him",
    "himself", "his", "how", "i", "if", "in", "into", "is", "it", "its", "itself", "me", "more",
    "most", "my", "myself", "no", "nor", "not", "of", "off", "on", "once", "only", "or", "other",
    "our", "ours", "ourselves", "out", "over", "own", "same", "she", "should", "so", "some",
    "such", "than", "that", "the", "their", "theirs", "them", "themselves", "then", "there",
    "these", "they", "this", "those", "through", "to", "too", "under", "until", "up", "very",
    "was", "we", "were", "what", "when", "where", "which", "while", "who", "whom", "why", "with",
    "would", "you", "your", "yours", "yourself", "yourselves",
];

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Minimum token length (bytes) to count. 0 and 1 both keep everything.
    pub min_len: usize,
    /// Drop the built-in stopword list.
    pub stopwords: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { min_len: 1, stopwords: false }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub bytes_in: u64,
    /// Tokens seen, before min-length / stopword filtering.
    pub tokens_seen: u64,
    /// Tokens counted, after filtering.
    pub tokens_counted: u64,
    pub unique: u64,
}

pub struct Counter {
    opts: Options,
    counts: HashMap<Box<[u8]>, u64, FxBuildHasher>,
    /// Lowercased partial token carried across a chunk boundary.
    pending: Vec<u8>,
    stats: Stats,
}

impl Counter {
    pub fn new(opts: Options) -> Self {
        Counter {
            opts,
            counts: HashMap::default(),
            pending: Vec::new(),
            stats: Stats::default(),
        }
    }

    /// Feed one chunk. A token split across chunks is counted once, whole.
    pub fn feed(&mut self, chunk: &[u8]) {
        self.stats.bytes_in += chunk.len() as u64;
        let mut i = 0;
        while i < chunk.len() {
            if chunk[i].is_ascii_alphanumeric() {
                let start = i;
                while i < chunk.len() && chunk[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                if i == chunk.len() {
                    // May continue in the next chunk: carry it, lowercased.
                    self.pending
                        .extend(chunk[start..].iter().map(|b| b.to_ascii_lowercase()));
                } else if self.pending.is_empty() {
                    self.count_token(&chunk[start..i]);
                } else {
                    self.pending
                        .extend(chunk[start..i].iter().map(|b| b.to_ascii_lowercase()));
                    let token = std::mem::take(&mut self.pending);
                    self.count_lowercased(&token);
                }
            } else {
                if !self.pending.is_empty() {
                    let token = std::mem::take(&mut self.pending);
                    self.count_lowercased(&token);
                }
                i += 1;
            }
        }
    }

    /// Flush a trailing token with no separator after it.
    pub fn finish(&mut self) {
        if !self.pending.is_empty() {
            let token = std::mem::take(&mut self.pending);
            self.count_lowercased(&token);
        }
        self.stats.unique = self.counts.len() as u64;
    }

    fn count_token(&mut self, raw: &[u8]) {
        self.stats.tokens_seen += 1;
        if raw.len() < self.opts.min_len {
            return;
        }
        // Fast path: already lowercase/digits — probe with the borrowed
        // slice, allocate only on first occurrence.
        if raw.iter().all(|b| !b.is_ascii_uppercase()) {
            if self.opts.stopwords && is_stopword(raw) {
                return;
            }
            self.stats.tokens_counted += 1;
            match self.counts.get_mut(raw) {
                Some(c) => *c += 1,
                None => {
                    self.counts.insert(raw.into(), 1);
                }
            }
        } else {
            let lowered: Vec<u8> = raw.iter().map(|b| b.to_ascii_lowercase()).collect();
            self.count_lowercased_inner(&lowered);
        }
    }

    fn count_lowercased(&mut self, token: &[u8]) {
        self.stats.tokens_seen += 1;
        if token.len() < self.opts.min_len {
            return;
        }
        self.count_lowercased_inner(token);
    }

    fn count_lowercased_inner(&mut self, token: &[u8]) {
        if self.opts.stopwords && is_stopword(token) {
            return;
        }
        self.stats.tokens_counted += 1;
        match self.counts.get_mut(token) {
            Some(c) => *c += 1,
            None => {
                self.counts.insert(token.into(), 1);
            }
        }
    }

    pub fn stats(&self) -> Stats {
        let mut s = self.stats;
        s.unique = self.counts.len() as u64;
        s
    }

    /// The `n` most frequent tokens (`n == 0` means all), ordered by count
    /// descending, then word ascending so ties are deterministic.
    pub fn top(&self, n: usize) -> Vec<(&[u8], u64)> {
        let mut all: Vec<(&[u8], u64)> =
            self.counts.iter().map(|(k, &c)| (k.as_ref(), c)).collect();
        all.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        if n > 0 {
            all.truncate(n);
        }
        all
    }
}

fn is_stopword(token: &[u8]) -> bool {
    // STOPWORDS is sorted; binary search over &str.
    match std::str::from_utf8(token) {
        Ok(s) => STOPWORDS.binary_search(&s).is_ok(),
        Err(_) => false,
    }
}

/// Stream all of `input` through a counter in 256 KB chunks.
pub fn count_reader<R: Read>(mut input: R, opts: Options) -> io::Result<Counter> {
    let mut counter = Counter::new(opts);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        counter.feed(&buf[..n]);
    }
    counter.finish();
    Ok(counter)
}
