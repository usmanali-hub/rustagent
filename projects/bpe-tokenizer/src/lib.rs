//! Byte-level Byte Pair Encoding (BPE) tokenizer, pure std Rust.
//!
//! The base vocabulary is the 256 possible bytes, so every input can be
//! encoded: there are no unknown tokens. Training learns merge rules
//! from a corpus by repeatedly merging the most frequent adjacent pair
//! inside words. Whitespace bytes are never merged across: each
//! whitespace byte stays its own token, and merges only happen inside
//! runs of non-whitespace bytes. That keeps encode/decode an exact
//! roundtrip for any UTF-8 text, including scripts the training corpus
//! never saw (they fall back to byte tokens).
//!
//! Model files are plain text:
//!
//! ```text
//! BPE1
//! vocab_size 512
//! merge 104 101
//! merge 256 108
//! ```
//!
//! Token ids 0..=255 are single bytes. Each `merge a b` line creates the
//! next id, whose bytes are `vocab[a]` followed by `vocab[b]`. Merges
//! are applied in file order (rank order) at encode time.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;

#[derive(Debug)]
pub enum BpeError {
    Io(std::io::Error),
    BadModel(String),
    BadTokenId(u32),
    VocabTooSmall(usize),
}

impl fmt::Display for BpeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BpeError::Io(e) => write!(f, "io error: {e}"),
            BpeError::BadModel(m) => write!(f, "bad model file: {m}"),
            BpeError::BadTokenId(id) => write!(f, "token id {id} is outside the vocabulary"),
            BpeError::VocabTooSmall(n) => {
                write!(f, "vocab_size {n} is below the 256 byte base vocabulary")
            }
        }
    }
}

impl std::error::Error for BpeError {}

impl From<std::io::Error> for BpeError {
    fn from(e: std::io::Error) -> Self {
        BpeError::Io(e)
    }
}

#[derive(Debug, Clone)]
pub struct BpeTokenizer {
    /// Merge rules in rank order: merges[i] creates token id 256 + i.
    merges: Vec<(u32, u32)>,
    /// Pair -> rank, for encode-time lookup.
    ranks: HashMap<(u32, u32), usize>,
    /// Token id -> byte sequence.
    vocab: Vec<Vec<u8>>,
}

/// Split bytes into segments: maximal runs of non-whitespace bytes, and
/// single whitespace bytes. Merges never cross a segment boundary.
fn segments(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 0..bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            if start < i {
                out.push(&bytes[start..i]);
            }
            out.push(&bytes[i..i + 1]);
            start = i + 1;
        }
    }
    if start < bytes.len() {
        out.push(&bytes[start..]);
    }
    out
}

/// Merge every occurrence of `pair` in `word` into `new_id`.
fn apply_merge(word: &mut Vec<u32>, pair: (u32, u32), new_id: u32) {
    let mut i = 0;
    let mut merged = Vec::with_capacity(word.len());
    while i < word.len() {
        if i + 1 < word.len() && word[i] == pair.0 && word[i + 1] == pair.1 {
            merged.push(new_id);
            i += 2;
        } else {
            merged.push(word[i]);
            i += 1;
        }
    }
    *word = merged;
}

impl BpeTokenizer {
    /// A tokenizer with only the 256 byte tokens (no merges). Encoding
    /// with it is the naive byte-level baseline.
    pub fn byte_level() -> BpeTokenizer {
        BpeTokenizer::from_merges(Vec::new())
    }

    fn from_merges(merges: Vec<(u32, u32)>) -> BpeTokenizer {
        let mut vocab: Vec<Vec<u8>> = (0u32..256).map(|b| vec![b as u8]).collect();
        let mut ranks = HashMap::new();
        for (rank, &(a, b)) in merges.iter().enumerate() {
            ranks.insert((a, b), rank);
            let mut bytes = vocab[a as usize].clone();
            bytes.extend_from_slice(&vocab[b as usize]);
            vocab.push(bytes);
        }
        BpeTokenizer { merges, ranks, vocab }
    }

    /// Train merges from `corpus` until the vocabulary reaches
    /// `vocab_size` tokens or no adjacent pair occurs at least twice.
    /// Ties break toward the lexicographically smallest pair, so
    /// training is deterministic for a given corpus.
    pub fn train(corpus: &str, vocab_size: usize) -> Result<BpeTokenizer, BpeError> {
        if vocab_size < 256 {
            return Err(BpeError::VocabTooSmall(vocab_size));
        }
        // Word frequencies over non-whitespace segments.
        let mut freq: HashMap<Vec<u8>, usize> = HashMap::new();
        for seg in segments(corpus.as_bytes()) {
            if seg.len() == 1 && seg[0].is_ascii_whitespace() {
                continue;
            }
            *freq.entry(seg.to_vec()).or_insert(0) += 1;
        }
        let mut words: Vec<(Vec<u32>, usize)> = freq
            .into_iter()
            .map(|(bytes, count)| (bytes.iter().map(|&b| b as u32).collect(), count))
            .collect();

        let mut merges: Vec<(u32, u32)> = Vec::new();
        while 256 + merges.len() < vocab_size {
            let mut pair_counts: HashMap<(u32, u32), usize> = HashMap::new();
            for (word, count) in &words {
                for pair in word.windows(2) {
                    *pair_counts.entry((pair[0], pair[1])).or_insert(0) += count;
                }
            }
            let best = pair_counts
                .iter()
                .filter(|(_, &c)| c >= 2)
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(&pair, _)| pair);
            let pair = match best {
                Some(p) => p,
                None => break,
            };
            let new_id = 256 + merges.len() as u32;
            merges.push(pair);
            for (word, _) in &mut words {
                apply_merge(word, pair, new_id);
            }
        }
        Ok(BpeTokenizer::from_merges(merges))
    }

    /// Encode text to token ids. Exact inverse of `decode` for any
    /// UTF-8 input.
    pub fn encode(&self, text: &str) -> Vec<u32> {
        let mut out = Vec::new();
        for seg in segments(text.as_bytes()) {
            if seg.len() == 1 && seg[0].is_ascii_whitespace() {
                out.push(seg[0] as u32);
                continue;
            }
            let mut word: Vec<u32> = seg.iter().map(|&b| b as u32).collect();
            loop {
                // Find the lowest-rank adjacent pair and merge it.
                let mut best: Option<(usize, (u32, u32))> = None;
                for pair in word.windows(2) {
                    if let Some(&rank) = self.ranks.get(&(pair[0], pair[1])) {
                        if best.map(|(r, _)| rank < r).unwrap_or(true) {
                            best = Some((rank, (pair[0], pair[1])));
                        }
                    }
                }
                match best {
                    Some((rank, pair)) => {
                        apply_merge(&mut word, pair, 256 + rank as u32);
                    }
                    None => break,
                }
            }
            out.extend(word);
        }
        out
    }

    /// Decode token ids back to text. For ids produced by `encode`
    /// this returns the original string exactly. Ids that splice bytes
    /// into invalid UTF-8 decode with replacement characters.
    pub fn decode(&self, ids: &[u32]) -> Result<String, BpeError> {
        let mut bytes = Vec::new();
        for &id in ids {
            let token = self
                .vocab
                .get(id as usize)
                .ok_or(BpeError::BadTokenId(id))?;
            bytes.extend_from_slice(token);
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn vocab_size(&self) -> usize {
        self.vocab.len()
    }

    pub fn merges(&self) -> &[(u32, u32)] {
        &self.merges
    }

    /// Bytes of one token, for inspection and stats.
    pub fn token_bytes(&self, id: u32) -> Option<&[u8]> {
        self.vocab.get(id as usize).map(|v| v.as_slice())
    }

    pub fn save(&self, path: &Path) -> Result<(), BpeError> {
        let mut text = String::from("BPE1\n");
        text.push_str(&format!("vocab_size {}\n", self.vocab.len()));
        for (a, b) in &self.merges {
            text.push_str(&format!("merge {a} {b}\n"));
        }
        std::fs::write(path, text)?;
        Ok(())
    }

    pub fn load(path: &Path) -> Result<BpeTokenizer, BpeError> {
        let text = std::fs::read_to_string(path)?;
        BpeTokenizer::from_model_str(&text)
    }

    pub fn from_model_str(text: &str) -> Result<BpeTokenizer, BpeError> {
        let mut lines = text.lines();
        match lines.next() {
            Some("BPE1") => {}
            other => {
                return Err(BpeError::BadModel(format!(
                    "expected BPE1 header, got {:?}",
                    other.unwrap_or("(empty file)")
                )))
            }
        }
        let mut merges: Vec<(u32, u32)> = Vec::new();
        for (i, line) in lines.enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("vocab_size") {
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() == 3 && parts[0] == "merge" {
                let a: u32 = parts[1]
                    .parse()
                    .map_err(|_| BpeError::BadModel(format!("line {}: bad id", i + 2)))?;
                let b: u32 = parts[2]
                    .parse()
                    .map_err(|_| BpeError::BadModel(format!("line {}: bad id", i + 2)))?;
                let next_id = 256 + merges.len() as u32;
                if a >= next_id || b >= next_id {
                    return Err(BpeError::BadModel(format!(
                        "line {}: merge references token {a}/{b} before it exists",
                        i + 2
                    )));
                }
                merges.push((a, b));
            } else {
                return Err(BpeError::BadModel(format!("line {}: cannot parse", i + 2)));
            }
        }
        Ok(BpeTokenizer::from_merges(merges))
    }
}
