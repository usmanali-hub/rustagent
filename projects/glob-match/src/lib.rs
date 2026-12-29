//! Glob pattern matching: compile a pattern once, match many strings.
//!
//! Supported constructs:
//! - `*` — any sequence of characters (including `/`, see [`Options`])
//! - `?` — any single character
//! - `[...]` — character class: sets (`[abc]`), ranges (`[a-z]`), negation
//!   (`[!abc]` or `[^abc]`); `]` is a literal when first in the class,
//!   `-` is a literal when first or last (or escaped)
//! - `**` as a complete path segment — zero or more path segments:
//!   `**/foo` matches `foo` and `a/b/foo`; `a/**/b` matches `a/b` and
//!   `a/x/y/b`; `a/**` matches `a` and `a/x/y`; a bare `**` matches
//!   everything. A `**` that is not a complete segment (e.g. `a**b`)
//!   behaves like `*`, and runs of three or more stars collapse to `*`.
//! - `\x` — literal `x` (escapes work inside character classes too)
//!
//! Matching is over Unicode scalar values (`char`), not bytes and not
//! grapheme clusters: `?` matches `é` and `🦀`, but not a multi-scalar
//! grapheme such as a flag or a ZWJ sequence. Matching is case-sensitive.
//! There is no brace expansion (`{a,b}` is literal text) and no POSIX
//! classes (`[[:alpha:]]` is a class containing `[`, `:`, `a`, `l`, `p`,
//! `h`, followed by a literal `]`).
//!
//! The matcher is a dynamic program over pattern tokens × text
//! characters, so it runs in O(tokens × chars) time and O(chars) extra
//! space. Pathological patterns such as `*a*a*a*a*b` against a long run
//! of `a`s — exponential for a naive recursive matcher — stay linear in
//! the text length for a fixed pattern.

use std::fmt;

/// Compilation options.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// When true, `*`, `?` and character classes do not match `/`
    /// (shell-style path matching); `**` segments still cross `/`.
    /// When false (the default), they match `/` like Python's
    /// `fnmatch.fnmatchcase`.
    pub literal_separator: bool,
}

/// Why a pattern failed to compile. Positions are character indices
/// into the pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// `[` with no closing `]` (this includes `[]` and `[!]`, where the
    /// `]` is a literal first member, leaving the class unterminated).
    UnterminatedClass { position: usize },
    /// A range whose end sorts before its start, e.g. `[z-a]`.
    InvalidRange { position: usize, lo: char, hi: char },
    /// The pattern ends with a lone `\`.
    TrailingEscape { position: usize },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnterminatedClass { position } => {
                write!(f, "unterminated character class at character {position}")
            }
            Error::InvalidRange { position, lo, hi } => write!(
                f,
                "invalid character range {lo:?}-{hi:?} in class at character {position}"
            ),
            Error::TrailingEscape { position } => {
                write!(f, "trailing backslash at character {position}")
            }
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Lit(char),
    AnyChar,
    Star,
    /// `**/` at the start of the pattern: empty, or any text ending in `/`.
    GlobStarSlash,
    /// `/**/` (one or more `**` segments between slashes): `/`, or
    /// `/` + any text + `/`.
    SlashGlobStarSlash,
    /// `/**` at the end (one or more trailing `**` segments): empty, or
    /// `/` + any text.
    SlashGlobStarEnd,
    Class { negated: bool, ranges: Vec<(char, char)> },
}

impl Token {
    fn is_star_like(&self) -> bool {
        matches!(
            self,
            Token::Star
                | Token::GlobStarSlash
                | Token::SlashGlobStarSlash
                | Token::SlashGlobStarEnd
        )
    }

    fn min_len(&self) -> usize {
        match self {
            Token::Lit(_) | Token::AnyChar | Token::Class { .. } => 1,
            // `/**/` must match at least the single `/` of `a/b`.
            Token::SlashGlobStarSlash => 1,
            Token::Star | Token::GlobStarSlash | Token::SlashGlobStarEnd => 0,
        }
    }

    fn matches_char(&self, c: char, literal_separator: bool) -> bool {
        match self {
            // A literal `/` in the pattern matches `/` in both modes;
            // literal_separator only stops `?` and classes crossing it.
            Token::Lit(want) => c == *want,
            Token::AnyChar => !(literal_separator && c == '/'),
            Token::Class { negated, ranges } => {
                if literal_separator && c == '/' {
                    return false;
                }
                let inside = ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi);
                inside != *negated
            }
            _ => unreachable!("matches_char called on a star-like token"),
        }
    }
}

/// A compiled glob pattern.
#[derive(Debug, Clone)]
pub struct Pattern {
    source: String,
    tokens: Vec<Token>,
    options: Options,
    /// Every literal / class endpoint is ASCII, so ASCII text can be
    /// matched byte-wise without collecting `char`s.
    ascii: bool,
    min_len: usize,
    /// Longest run of consecutive literals strictly inside the pattern
    /// (not the leading or trailing run, which are checked as prefix /
    /// suffix). Any match must contain it as a substring, so it is a
    /// cheap rejection prefilter. `None` when no run has length >= 2.
    interior_literal: Option<String>,
}

/// Reusable matching buffers, so matching many strings against one
/// pattern does not allocate per string.
#[derive(Debug, Default)]
pub struct Scratch {
    dp: Vec<u8>,
    next: Vec<u8>,
    chars: Vec<char>,
}

impl Scratch {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Pattern {
    /// Compile with default options (`*`/`?`/classes match `/`,
    /// fnmatch-style).
    pub fn compile(pattern: &str) -> Result<Pattern, Error> {
        Self::compile_with_options(pattern, Options::default())
    }

    pub fn compile_with_options(pattern: &str, options: Options) -> Result<Pattern, Error> {
        let chars: Vec<char> = pattern.chars().collect();
        let mut tokens: Vec<Token> = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            match chars[i] {
                '\\' => {
                    if i + 1 >= chars.len() {
                        return Err(Error::TrailingEscape { position: i });
                    }
                    tokens.push(Token::Lit(chars[i + 1]));
                    i += 2;
                }
                '*' => {
                    let mut run = 0;
                    while i + run < chars.len() && chars[i + run] == '*' {
                        run += 1;
                    }
                    if run == 2
                        && i + 2 < chars.len()
                        && chars[i + 2] == '/'
                        && (i == 0
                            || matches!(tokens.last(), Some(Token::GlobStarSlash)))
                    {
                        tokens.push(Token::GlobStarSlash);
                        i += 3;
                    } else {
                        // Bare `**`, non-segment `**`, and runs of 3+
                        // stars all collapse to a single `*`.
                        tokens.push(Token::Star);
                        i += run;
                    }
                }
                '/' => {
                    // `/**` as complete segment(s): one or more `**`
                    // segments separated by slashes collapse into one
                    // token, so `a/**/**/b` and `a/**/**` behave like
                    // `a/**/b` and `a/**`.
                    if is_globstar_segment(&chars, i) {
                        let mut j = i;
                        loop {
                            j += 3; // consume "/**"
                            if j == chars.len() {
                                tokens.push(Token::SlashGlobStarEnd);
                                i = j;
                                break;
                            }
                            // chars[j] == '/'
                            if is_globstar_segment(&chars, j) {
                                continue;
                            }
                            tokens.push(Token::SlashGlobStarSlash);
                            i = j + 1;
                            break;
                        }
                    } else {
                        tokens.push(Token::Lit('/'));
                        i += 1;
                    }
                }
                '?' => {
                    tokens.push(Token::AnyChar);
                    i += 1;
                }
                '[' => {
                    let (token, consumed) = parse_class(&chars, i)?;
                    tokens.push(token);
                    i += consumed;
                }
                c => {
                    tokens.push(Token::Lit(c));
                    i += 1;
                }
            }
        }

        let ascii = tokens.iter().all(|t| match t {
            Token::Lit(c) => c.is_ascii(),
            Token::Class { ranges, .. } => {
                ranges.iter().all(|&(lo, hi)| lo.is_ascii() && hi.is_ascii())
            }
            _ => true,
        });
        let min_len = tokens.iter().map(Token::min_len).sum();
        let interior_literal = longest_interior_literal(&tokens);
        Ok(Pattern {
            source: pattern.to_string(),
            tokens,
            options,
            ascii,
            min_len,
            interior_literal,
        })
    }

    /// The pattern text this was compiled from.
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn options(&self) -> Options {
        self.options
    }

    /// Number of compiled tokens (a collapsed star run is one token).
    pub fn token_count(&self) -> usize {
        self.tokens.len()
    }

    /// Does `text` match the whole pattern?
    pub fn is_match(&self, text: &str) -> bool {
        self.matches_with_scratch(text, &mut Scratch::new())
    }

    /// [`Pattern::is_match`] with caller-owned reusable buffers.
    pub fn matches_with_scratch(&self, text: &str, scratch: &mut Scratch) -> bool {
        if let Some(run) = &self.interior_literal {
            if !text.contains(run.as_str()) {
                return false;
            }
        }
        if self.ascii && text.is_ascii() {
            let bytes = text.as_bytes();
            self.run_dp(bytes.len(), |idx| bytes[idx] as char, scratch)
        } else {
            scratch.chars.clear();
            scratch.chars.extend(text.chars());
            // Split the borrow: chars are read while dp/next are written.
            let chars = std::mem::take(&mut scratch.chars);
            let result = self.run_dp(chars.len(), |idx| chars[idx], scratch);
            scratch.chars = chars;
            result
        }
    }

    fn run_dp(
        &self,
        n: usize,
        get: impl Fn(usize) -> char,
        scratch: &mut Scratch,
    ) -> bool {
        if n < self.min_len {
            return false;
        }
        // Leading literals must be a prefix, trailing literals a suffix.
        // Sound for any match, and rejects most non-matches in O(run).
        let mut prefix = 0;
        while prefix < self.tokens.len() {
            match self.tokens[prefix] {
                Token::Lit(c) => {
                    if prefix >= n || get(prefix) != c {
                        return false;
                    }
                    prefix += 1;
                }
                _ => break,
            }
        }
        let mut suffix = 0;
        while suffix < self.tokens.len() {
            match self.tokens[self.tokens.len() - 1 - suffix] {
                Token::Lit(c) => {
                    if suffix >= n || get(n - 1 - suffix) != c {
                        return false;
                    }
                    suffix += 1;
                }
                _ => break,
            }
        }
        if !self.tokens.iter().any(Token::is_star_like) {
            // No star-like token: min_len == token count, and n >= that.
            // Exact length plus per-token check is the whole match.
            if n != self.tokens.len() {
                return false;
            }
            return self
                .tokens
                .iter()
                .enumerate()
                .all(|(idx, t)| t.matches_char(get(idx), self.options.literal_separator));
        }

        let lit_sep = self.options.literal_separator;
        scratch.dp.clear();
        scratch.dp.resize(n + 1, 0);
        scratch.next.clear();
        scratch.next.resize(n + 1, 0);
        scratch.dp[0] = 1;

        for token in &self.tokens {
            for v in scratch.next.iter_mut() {
                *v = 0;
            }
            match token {
                Token::Lit(_) | Token::AnyChar | Token::Class { .. } => {
                    for j in 0..n {
                        if scratch.dp[j] != 0 && token.matches_char(get(j), lit_sep) {
                            scratch.next[j + 1] = 1;
                        }
                    }
                }
                Token::Star => {
                    for j in 0..=n {
                        let extend = j > 0
                            && scratch.next[j - 1] != 0
                            && !(lit_sep && get(j - 1) == '/');
                        if scratch.dp[j] != 0 || extend {
                            scratch.next[j] = 1;
                        }
                    }
                }
                Token::GlobStarSlash => {
                    // Empty, or text ending in '/' reached from any
                    // earlier position (segment boundaries are enforced
                    // by construction: this token only follows the start
                    // of the pattern or another `**` token).
                    let mut seen_dp = false;
                    for j in 0..=n {
                        if j > 0 && scratch.dp[j - 1] != 0 {
                            seen_dp = true;
                        }
                        if scratch.dp[j] != 0 || (j > 0 && get(j - 1) == '/' && seen_dp) {
                            scratch.next[j] = 1;
                        }
                    }
                }
                Token::SlashGlobStarSlash => {
                    // `/` alone, or `/` + anything + `/`, starting at a
                    // `/` the previous tokens reached.
                    let mut seen_slash = false;
                    for j in 0..=n {
                        if j > 0 && scratch.dp[j - 1] != 0 && get(j - 1) == '/' {
                            seen_slash = true;
                        }
                        if j > 0 && get(j - 1) == '/' && seen_slash {
                            scratch.next[j] = 1;
                        }
                    }
                }
                Token::SlashGlobStarEnd => {
                    // Empty, or `/` + anything.
                    let mut seen_slash = false;
                    for j in 0..=n {
                        if j > 0 && scratch.dp[j - 1] != 0 && get(j - 1) == '/' {
                            seen_slash = true;
                        }
                        if scratch.dp[j] != 0 || seen_slash {
                            scratch.next[j] = 1;
                        }
                    }
                }
            }
            std::mem::swap(&mut scratch.dp, &mut scratch.next);
        }
        scratch.dp[n] != 0
    }
}

/// True when `chars[i..]` is `/**` as a complete segment: exactly two
/// stars, followed by `/` or end of pattern. `chars[i]` must be `/`.
fn is_globstar_segment(chars: &[char], i: usize) -> bool {
    i + 2 < chars.len()
        && chars[i + 1] == '*'
        && chars[i + 2] == '*'
        && (i + 3 == chars.len() || chars[i + 3] == '/')
}

/// Longest run of consecutive `Lit` tokens that touches neither end of
/// the token list, as a string, if it has length >= 2.
fn longest_interior_literal(tokens: &[Token]) -> Option<String> {
    let mut best: Option<(usize, usize)> = None; // (start, len)
    let mut i = 0;
    while i < tokens.len() {
        if matches!(tokens[i], Token::Lit(_)) {
            let start = i;
            while i < tokens.len() && matches!(tokens[i], Token::Lit(_)) {
                i += 1;
            }
            let len = i - start;
            if start > 0 && i < tokens.len() && len >= 2 {
                if best.map_or(true, |(_, best_len)| len > best_len) {
                    best = Some((start, len));
                }
            }
        } else {
            i += 1;
        }
    }
    best.map(|(start, len)| {
        tokens[start..start + len]
            .iter()
            .map(|t| match t {
                Token::Lit(c) => *c,
                _ => unreachable!(),
            })
            .collect()
    })
}

/// Parse a character class starting at `chars[start] == '['`.
/// Returns the token and the number of pattern characters consumed.
fn parse_class(chars: &[char], start: usize) -> Result<(Token, usize), Error> {
    let mut i = start + 1;
    let mut negated = false;
    if i < chars.len() && (chars[i] == '!' || chars[i] == '^') {
        negated = true;
        i += 1;
    }
    // Collect member characters first (with an escaped flag), then
    // interpret `-` between two members as a range. This makes `-`
    // literal when first/last, `[a-b-c]` = {a-b, -, c}, and `[--0]`
    // the range '-'..'0'.
    let mut items: Vec<(char, bool)> = Vec::new();
    loop {
        if i >= chars.len() {
            return Err(Error::UnterminatedClass { position: start });
        }
        match chars[i] {
            ']' if !items.is_empty() => {
                i += 1;
                break;
            }
            '\\' => {
                if i + 1 >= chars.len() {
                    return Err(Error::TrailingEscape { position: i });
                }
                items.push((chars[i + 1], true));
                i += 2;
            }
            c => {
                items.push((c, false));
                i += 1;
            }
        }
    }

    let mut ranges: Vec<(char, char)> = Vec::new();
    let mut k = 0;
    while k < items.len() {
        if k + 2 < items.len() && items[k + 1] == ('-', false) {
            let (lo, _) = items[k];
            let (hi, _) = items[k + 2];
            if hi < lo {
                return Err(Error::InvalidRange {
                    position: start,
                    lo,
                    hi,
                });
            }
            ranges.push((lo, hi));
            k += 3;
        } else {
            ranges.push((items[k].0, items[k].0));
            k += 1;
        }
    }
    Ok((Token::Class { negated, ranges }, i - start))
}

/// Convenience: compile `pattern` (default options) and match `text`.
pub fn is_glob_match(pattern: &str, text: &str) -> Result<bool, Error> {
    Ok(Pattern::compile(pattern)?.is_match(text))
}
