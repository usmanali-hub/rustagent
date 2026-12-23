//! text-chunker: split a document into overlapping chunks for RAG indexing.
//!
//! Three strategies, all measured in Unicode scalar values ("chars", the
//! same unit as Python string indices), never bytes:
//!
//! - `fixed`: exact sliding windows of `chunk_size` chars, stepping
//!   `chunk_size - overlap`. Windows cover the whole document, including
//!   leading/trailing whitespace.
//! - `sentence`: sentences are packed greedily up to `chunk_size`; the
//!   next chunk re-includes trailing sentences totalling at most
//!   `overlap` chars. A sentence longer than `chunk_size` is hard-split
//!   into fixed windows with the same overlap.
//! - `paragraph`: paragraphs (blank-line separated) are packed the same
//!   way; an oversized paragraph falls back to sentence packing, then
//!   to hard splitting.
//!
//! Every chunk carries `start_char`/`end_char` offsets into the source
//! such that `source_chars[start_char..end_char]` is exactly the chunk
//! text. Sentence/paragraph chunks are trimmed of surrounding
//! whitespace, so the union of chunks may skip separator whitespace,
//! but every non-whitespace char is covered by at least one chunk.
//! An empty or whitespace-only document yields zero chunks under every
//! strategy.
//!
//! `approx_tokens` is `ceil(char_len / 4)` — a crude sizing hint, not a
//! tokenizer count. See the README failure modes.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    Fixed,
    Sentence,
    Paragraph,
}

impl Strategy {
    pub fn parse(s: &str) -> Option<Strategy> {
        match s {
            "fixed" => Some(Strategy::Fixed),
            "sentence" => Some(Strategy::Sentence),
            "paragraph" => Some(Strategy::Paragraph),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Strategy::Fixed => "fixed",
            Strategy::Sentence => "sentence",
            Strategy::Paragraph => "paragraph",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub strategy: Strategy,
    pub chunk_size: usize,
    pub overlap: usize,
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.chunk_size == 0 {
            return Err("chunk size must be at least 1".to_string());
        }
        if self.overlap >= self.chunk_size {
            return Err(format!(
                "overlap ({}) must be smaller than chunk size ({})",
                self.overlap, self.chunk_size
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub index: usize,
    pub start_char: usize,
    pub end_char: usize,
    pub text: String,
}

impl Chunk {
    pub fn char_len(&self) -> usize {
        self.end_char - self.start_char
    }

    /// Crude sizing hint: ceil(chars / 4). Not a tokenizer count.
    pub fn approx_tokens(&self) -> usize {
        (self.char_len() + 3) / 4
    }
}

type Span = (usize, usize);

fn trim_span(chars: &[char], mut start: usize, mut end: usize) -> Option<Span> {
    while start < end && chars[start].is_whitespace() {
        start += 1;
    }
    while end > start && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    if start < end {
        Some((start, end))
    } else {
        None
    }
}

fn skip_whitespace(chars: &[char], mut i: usize, end: usize) -> usize {
    while i < end && chars[i].is_whitespace() {
        i += 1;
    }
    i
}

const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "sr", "jr", "st", "vs", "etc", "e.g", "i.e", "u.s", "u.k",
    "u.s.a", "approx", "fig", "no", "dept", "est", "inc", "ltd", "co", "jan", "feb", "mar", "apr",
    "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec",
];

/// True if the '.' at `dot` ends an abbreviation or a single-capital
/// initial ("Dr.", "e.g.", "A. Smith") rather than a sentence.
fn is_abbreviation_dot(chars: &[char], dot: usize) -> bool {
    let mut start = dot;
    while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '.') {
        start -= 1;
    }
    if start == dot {
        return false;
    }
    let token: String = chars[start..dot].iter().collect::<String>().to_lowercase();
    if ABBREVIATIONS.contains(&token.as_str()) {
        return true;
    }
    // Single uppercase initial: "A." in "A. Smith".
    token.chars().count() == 1 && chars[start].is_uppercase()
}

fn is_terminator(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…')
}

fn is_closing(c: char) -> bool {
    matches!(c, '"' | '\'' | '”' | '’' | ')' | ']' | '}' | '»')
}

/// Sentence spans inside `chars[start..end]`, trimmed of whitespace.
/// A sentence ends at a terminator run (`.`, `!`, `?`, `…`, `...`,
/// `?!`) plus any closing quotes/brackets, when followed by whitespace
/// or the end of the range; a blank line also ends a sentence, so
/// headings without punctuation stay their own unit.
fn sentence_units(chars: &[char], start: usize, end: usize) -> Vec<Span> {
    let mut units = Vec::new();
    let mut unit_start = skip_whitespace(chars, start, end);
    let mut i = unit_start;
    while i < end {
        let c = chars[i];
        if is_terminator(c) {
            let mut j = i;
            while j < end && is_terminator(chars[j]) {
                j += 1;
            }
            let mut k = j;
            while k < end && is_closing(chars[k]) {
                k += 1;
            }
            let followed = k >= end || chars[k].is_whitespace();
            let abbrev = j == i + 1 && c == '.' && is_abbreviation_dot(chars, i);
            if followed && !abbrev {
                if let Some(span) = trim_span(chars, unit_start, k) {
                    units.push(span);
                }
                unit_start = skip_whitespace(chars, k, end);
                i = unit_start;
                continue;
            }
            i = j;
            continue;
        }
        if c == '\n' {
            // Blank line: another '\n' after only spaces/tabs/CR.
            let mut j = i + 1;
            while j < end && matches!(chars[j], ' ' | '\t' | '\r') {
                j += 1;
            }
            if j < end && chars[j] == '\n' {
                if let Some(span) = trim_span(chars, unit_start, i) {
                    units.push(span);
                }
                unit_start = skip_whitespace(chars, j, end);
                i = unit_start;
                continue;
            }
        }
        i += 1;
    }
    if let Some(span) = trim_span(chars, unit_start, end) {
        units.push(span);
    }
    units
}

/// Paragraph spans: blocks separated by blank lines, trimmed.
fn paragraph_units(chars: &[char]) -> Vec<Span> {
    let end = chars.len();
    let mut units = Vec::new();
    let mut block_start = 0;
    let mut i = 0;
    while i < end {
        if chars[i] == '\n' {
            let mut j = i + 1;
            while j < end && matches!(chars[j], ' ' | '\t' | '\r') {
                j += 1;
            }
            if j < end && chars[j] == '\n' {
                if let Some(span) = trim_span(chars, block_start, i) {
                    units.push(span);
                }
                block_start = j + 1;
                i = block_start;
                continue;
            }
        }
        i += 1;
    }
    if let Some(span) = trim_span(chars, block_start, end) {
        units.push(span);
    }
    units
}

/// Fixed windows over one oversized span, stepping `size - overlap`.
fn hard_pieces(span: Span, config: &Config, out: &mut Vec<Span>) {
    let step = config.chunk_size - config.overlap;
    let mut start = span.0;
    loop {
        let end = (start + config.chunk_size).min(span.1);
        out.push((start, end));
        if end >= span.1 {
            break;
        }
        start += step;
    }
}

/// Replace every unit longer than `chunk_size` with smaller pieces:
/// paragraph units first fall back to sentences, then any still-oversized
/// piece is hard-split. Afterwards every unit fits in one chunk.
fn expand_oversized(chars: &[char], units: Vec<Span>, config: &Config) -> Vec<Span> {
    let mut out = Vec::with_capacity(units.len());
    for unit in units {
        if unit.1 - unit.0 <= config.chunk_size {
            out.push(unit);
        } else if config.strategy == Strategy::Paragraph {
            for sentence in sentence_units(chars, unit.0, unit.1) {
                if sentence.1 - sentence.0 <= config.chunk_size {
                    out.push(sentence);
                } else {
                    hard_pieces(sentence, config, &mut out);
                }
            }
        } else {
            hard_pieces(unit, config, &mut out);
        }
    }
    out
}

/// Greedily pack units into chunks of at most `chunk_size` chars
/// (span length, including internal separator whitespace). The next
/// chunk re-includes the longest trailing run of units whose span is at
/// most `overlap` chars, provided that run plus the next new unit still
/// fits — so every chunk after the first contains new material, and
/// overlap is at unit granularity: it can be less than requested when
/// the trailing unit alone is longer than `overlap`.
fn pack_units(units: &[Span], config: &Config) -> Vec<Span> {
    let mut chunks = Vec::new();
    let n = units.len();
    let mut i = 0;
    while i < n {
        let start = units[i].0;
        let mut j = i + 1;
        while j < n && units[j].1 - start <= config.chunk_size {
            j += 1;
        }
        let end = units[j - 1].1;
        chunks.push((start, end));
        if j >= n {
            break;
        }
        let mut next = j;
        if config.overlap > 0 {
            for cand in (i + 1)..j {
                if end - units[cand].0 <= config.overlap
                    && units[j].1 - units[cand].0 <= config.chunk_size
                {
                    next = cand;
                    break;
                }
            }
        }
        i = next;
    }
    chunks
}

/// Chunk one document. Empty or whitespace-only input yields no chunks.
pub fn chunk_text(text: &str, config: &Config) -> Result<Vec<Chunk>, String> {
    config.validate()?;
    let chars: Vec<char> = text.chars().collect();
    if chars.iter().all(|c| c.is_whitespace()) {
        return Ok(Vec::new());
    }
    let spans: Vec<Span> = match config.strategy {
        Strategy::Fixed => {
            let mut out = Vec::new();
            hard_pieces((0, chars.len()), config, &mut out);
            out
        }
        Strategy::Sentence => {
            let units = expand_oversized(&chars, sentence_units(&chars, 0, chars.len()), config);
            pack_units(&units, config)
        }
        Strategy::Paragraph => {
            let units = expand_oversized(&chars, paragraph_units(&chars), config);
            pack_units(&units, config)
        }
    };
    Ok(spans
        .into_iter()
        .enumerate()
        .map(|(index, (start_char, end_char))| Chunk {
            index,
            start_char,
            end_char,
            text: chars[start_char..end_char].iter().collect(),
        })
        .collect())
}

fn escape_json_into(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// One JSONL line for a chunk (no trailing newline). Non-ASCII text is
/// emitted as UTF-8, not \u escapes.
pub fn format_jsonl(doc_id: &str, strategy: Strategy, chunk: &Chunk) -> String {
    let mut out = String::with_capacity(chunk.text.len() + 128);
    out.push_str("{\"doc_id\": ");
    escape_json_into(&mut out, doc_id);
    out.push_str(&format!(
        ", \"chunk_index\": {}, \"start_char\": {}, \"end_char\": {}, \"char_len\": {}, \"approx_tokens\": {}, \"strategy\": ",
        chunk.index,
        chunk.start_char,
        chunk.end_char,
        chunk.char_len(),
        chunk.approx_tokens()
    ));
    escape_json_into(&mut out, strategy.as_str());
    out.push_str(", \"text\": ");
    escape_json_into(&mut out, &chunk.text);
    out.push('}');
    out
}
