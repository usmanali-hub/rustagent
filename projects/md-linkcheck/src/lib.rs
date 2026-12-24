//! Markdown link/anchor checker, std only.
//!
//! Scans `.md` / `.markdown` files recursively, extracts inline links,
//! images and reference links (full, collapsed and shortcut), and verifies:
//! relative file targets exist, and `#anchors` match a GitHub-style heading
//! slug in the target file. Links inside fenced code blocks, indented code
//! and inline code spans are ignored. External URLs are counted, not fetched.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken {
    pub file: String,
    pub line: usize,
    pub target: String,
    pub reason: String, // missing-file | missing-anchor | undefined-reference
}

#[derive(Debug, Default)]
pub struct Report {
    pub files: usize,
    pub links: usize,
    pub broken: Vec<Broken>,
}

/// GitHub heading slug: lowercase, drop punctuation other than `-`/`_`,
/// spaces become hyphens. Unicode alphanumerics are kept.
pub fn slugify(heading: &str) -> String {
    let mut out = String::new();
    for c in heading.trim().chars() {
        if c == ' ' {
            out.push('-');
        } else if c == '-' || c == '_' || c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        }
        // everything else (punctuation, backticks, emphasis markers) drops
    }
    out
}

/// Percent-decode `%XX` sequences; invalid sequences pass through unchanged.
/// `+` is a literal plus in a path, not a space.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn is_external(target: &str) -> bool {
    if target.starts_with("//") {
        return true;
    }
    // scheme: ALPHA *( ALPHA / DIGIT / "+" / "-" / "." ) ":"
    let mut chars = target.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    for c in chars {
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.') {
            return false;
        }
    }
    false
}

fn normalize_label(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Remove inline code spans (a run of N backticks closed by a run of
/// exactly N). An unmatched run is literal text and stays.
fn strip_inline_code(line: &str) -> String {
    if !line.contains('`') {
        return line.to_string();
    }
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`' {
            let mut j = i;
            while j < chars.len() && chars[j] == '`' {
                j += 1;
            }
            let run = j - i;
            // find closing run of exactly `run`
            let mut k = j;
            let mut close: Option<usize> = None;
            while k < chars.len() {
                if chars[k] == '`' {
                    let mut m = k;
                    while m < chars.len() && chars[m] == '`' {
                        m += 1;
                    }
                    if m - k == run {
                        close = Some(m);
                        break;
                    }
                    k = m;
                } else {
                    k += 1;
                }
            }
            match close {
                Some(end) => {
                    out.push(' ');
                    i = end;
                }
                None => {
                    out.extend(&chars[i..j]);
                    i = j;
                }
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

struct Fence {
    ch: char,
    len: usize,
}

/// If the line opens/closes a fence, return (char, run length, rest-is-blank).
fn fence_marker(line: &str) -> Option<(char, usize, bool)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None; // indented code, not a fence
    }
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let run = 1 + chars.take_while(|&c| c == first).count();
    if run < 3 {
        return None;
    }
    let rest = &trimmed[run..];
    Some((first, run, rest.trim().is_empty()))
}

fn is_indented_code(line: &str) -> bool {
    line.starts_with("    ") || line.starts_with('\t')
}

/// ATX heading text, if this line is one (`#` .. `######`).
fn atx_heading(line: &str) -> Option<String> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(|c: char| c == ' ' || c == '\t') {
        return None;
    }
    let mut text = rest.trim().to_string();
    // closing sequence: trailing #'s preceded by a space
    let stripped = text.trim_end_matches('#');
    if stripped.len() < text.len() && (stripped.is_empty() || stripped.ends_with(' ')) {
        text = stripped.trim_end().to_string();
    }
    Some(text)
}

fn is_setext_underline(line: &str) -> bool {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return false;
    }
    let t = trimmed.trim_end();
    !t.is_empty() && (t.chars().all(|c| c == '=') || t.chars().all(|c| c == '-'))
}

/// Parse a reference definition `[label]: target "optional title"`.
/// Returns (normalized label, target). Footnote definitions return None.
fn reference_def(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 || !trimmed.starts_with('[') {
        return None;
    }
    let close = trimmed.find("]:")?;
    let label = &trimmed[1..close];
    if label.is_empty() || label.starts_with('^') {
        return None;
    }
    let rest = trimmed[close + 2..].trim_start();
    if rest.is_empty() {
        return None;
    }
    let target = if let Some(stripped) = rest.strip_prefix('<') {
        stripped.split('>').next()?.to_string()
    } else {
        rest.split_whitespace().next()?.to_string()
    };
    Some((normalize_label(label), target))
}

/// Lines of a document with fenced-code and YAML-frontmatter lines removed,
/// as (1-based line number, line). Frontmatter only at the very start.
fn content_lines(text: &str) -> Vec<(usize, String)> {
    let raw: Vec<&str> = text.lines().collect();
    let mut start = 0;
    if raw.first().map(|l| l.trim_end()) == Some("---") {
        if let Some(end) = raw[1..].iter().position(|l| {
            let t = l.trim_end();
            t == "---" || t == "..."
        }) {
            start = end + 2;
        }
    }
    let mut out = Vec::new();
    let mut fence: Option<Fence> = None;
    for (idx, line) in raw.iter().enumerate().skip(start) {
        let line = line.trim_end_matches('\r');
        match &fence {
            Some(f) => {
                if let Some((ch, len, blank)) = fence_marker(line) {
                    if ch == f.ch && len >= f.len && blank {
                        fence = None;
                    }
                }
            }
            None => {
                if let Some((ch, len, _)) = fence_marker(line) {
                    fence = Some(Fence { ch, len });
                } else {
                    out.push((idx + 1, line.to_string()));
                }
            }
        }
    }
    out
}

/// All heading slugs in a document, with GitHub duplicate suffixes
/// (`intro`, `intro-1`, `intro-2`, ...).
pub fn heading_slugs(text: &str) -> HashSet<String> {
    let mut slugs = HashSet::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut prev: Option<String> = None;
    for (_, line) in content_lines(text) {
        if is_indented_code(&line) {
            prev = None;
            continue;
        }
        if let Some(text) = atx_heading(&line) {
            push_slug(&mut slugs, &mut counts, &text);
            prev = None;
            continue;
        }
        if is_setext_underline(&line) {
            if let Some(p) = prev.take() {
                let p = p.trim();
                if !p.is_empty() && reference_def(&p).is_none() {
                    push_slug(&mut slugs, &mut counts, p);
                    continue;
                }
            }
            prev = None;
            continue;
        }
        prev = if line.trim().is_empty() {
            None
        } else {
            Some(line)
        };
    }
    slugs
}

fn push_slug(slugs: &mut HashSet<String>, counts: &mut HashMap<String, usize>, text: &str) {
    // Strip inline HTML tags and link/image syntax down to their text.
    let mut cleaned = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' => {
                for c2 in chars.by_ref() {
                    if c2 == '>' {
                        break;
                    }
                }
            }
            '[' | ']' | '!' => {}
            '(' => {
                // link destination: drop through matching ')'
                let mut depth = 1;
                for c2 in chars.by_ref() {
                    if c2 == '(' {
                        depth += 1;
                    } else if c2 == ')' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                }
            }
            _ => cleaned.push(c),
        }
    }
    let base = slugify(&cleaned);
    let n = counts.entry(base.clone()).or_insert(0);
    let slug = if *n == 0 {
        base.clone()
    } else {
        format!("{}-{}", base, n)
    };
    *n += 1;
    slugs.insert(slug);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkKind {
    Inline(String),          // target
    Reference(String),       // normalized label, full or collapsed
    Shortcut(String),        // normalized label, only a link if defined
}

#[derive(Debug, Clone)]
pub struct FoundLink {
    pub line: usize,
    pub kind: LinkKind,
}

/// Extract links from one (code-stripped) line.
fn extract_from_line(line: &str, line_no: usize, out: &mut Vec<FoundLink>) {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i] != '[' {
            i += 1;
            continue;
        }
        // matching ']' with nesting
        let mut depth = 1;
        let mut j = i + 1;
        while j < chars.len() && depth > 0 {
            match chars[j] {
                '\\' => j += 1,
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
            j += 1;
        }
        if depth != 0 {
            break;
        }
        let text: String = chars[i + 1..j - 1].iter().collect();
        if text.starts_with('^') {
            i = j; // footnote reference
            continue;
        }
        if j < chars.len() && chars[j] == '(' {
            // inline target, balanced parens
            let mut depth = 1;
            let mut k = j + 1;
            while k < chars.len() && depth > 0 {
                match chars[k] {
                    '\\' => k += 1,
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                k += 1;
            }
            if depth != 0 {
                break;
            }
            let inside: String = chars[j + 1..k - 1].iter().collect();
            out.push(FoundLink {
                line: line_no,
                kind: LinkKind::Inline(parse_inline_target(&inside)),
            });
            i = k;
        } else if j < chars.len() && chars[j] == '[' {
            if let Some(close) = chars[j + 1..].iter().position(|&c| c == ']') {
                let label: String = chars[j + 1..j + 1 + close].iter().collect();
                let label = if label.is_empty() { text } else { label };
                out.push(FoundLink {
                    line: line_no,
                    kind: LinkKind::Reference(normalize_label(&label)),
                });
                i = j + 1 + close + 1;
            } else {
                i = j;
            }
        } else if j < chars.len() && chars[j] == ':' {
            i = j; // definition-like, handled elsewhere
        } else {
            if !text.trim().is_empty() {
                out.push(FoundLink {
                    line: line_no,
                    kind: LinkKind::Shortcut(normalize_label(&text)),
                });
            }
            i = j;
        }
    }
}

fn parse_inline_target(inside: &str) -> String {
    let t = inside.trim();
    if let Some(rest) = t.strip_prefix('<') {
        if let Some(end) = rest.find('>') {
            return rest[..end].to_string();
        }
    }
    // bare target: up to first whitespace (title follows), honoring \ escapes
    let mut out = String::new();
    let mut chars = t.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else if c.is_whitespace() {
            break;
        } else {
            out.push(c);
        }
    }
    out
}

fn is_markdown(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("md") | Some("markdown")
    )
}

fn collect_files(paths: &[PathBuf], out: &mut Vec<PathBuf>) -> io::Result<()> {
    for path in paths {
        let meta = fs::metadata(path)?;
        if meta.is_file() {
            out.push(path.clone());
        } else if meta.is_dir() {
            collect_dir(path, out)?;
        }
    }
    Ok(())
}

fn collect_dir(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for entry in entries {
        let name = entry.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let ft = match fs::metadata(&entry) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if ft.is_dir() {
            if name == ".git" || name == "target" || name == "node_modules" {
                continue;
            }
            collect_dir(&entry, out)?;
        } else if ft.is_file() && is_markdown(&entry) {
            out.push(entry);
        }
    }
    Ok(())
}

/// Lexically normalize `.` / `..` without touching the filesystem
/// (so `../` traversal resolves the same whether or not links are symlinks).
fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

struct Checker {
    slug_cache: HashMap<PathBuf, HashSet<String>>,
}

impl Checker {
    fn has_slug(&mut self, path: &Path, anchor: &str) -> bool {
        if !self.slug_cache.contains_key(path) {
            let slugs = fs::read(path)
                .map(|b| heading_slugs(&String::from_utf8_lossy(&b)))
                .unwrap_or_default();
            self.slug_cache.insert(path.to_path_buf(), slugs);
        }
        self.slug_cache[path].contains(anchor)
    }

    /// Returns Some(reason) if the target is broken.
    fn check_target(&mut self, source: &Path, target: &str) -> Option<&'static str> {
        if target.is_empty() || is_external(target) {
            return None;
        }
        let (path_part, anchor) = match target.split_once('#') {
            Some((p, a)) => (p, Some(a)),
            None => (target, None),
        };
        let path_part = path_part.split('?').next().unwrap_or("");
        let decoded_path = percent_decode(path_part);
        let decoded_anchor = anchor.map(percent_decode).unwrap_or_default();

        if decoded_path.is_empty() {
            if decoded_anchor.is_empty() {
                return None;
            }
            return if self.has_slug(source, &decoded_anchor) {
                None
            } else {
                Some("missing-anchor")
            };
        }

        let base = source.parent().unwrap_or_else(|| Path::new("."));
        let resolved = if Path::new(&decoded_path).is_absolute() {
            normalize_path(Path::new(&decoded_path))
        } else {
            normalize_path(&base.join(&decoded_path))
        };
        let meta = match fs::metadata(&resolved) {
            Ok(m) => m,
            Err(_) => return Some("missing-file"),
        };
        if decoded_anchor.is_empty() {
            return None;
        }
        if meta.is_file() && is_markdown(&resolved) {
            if self.has_slug(&resolved, &decoded_anchor) {
                None
            } else {
                Some("missing-anchor")
            }
        } else if is_line_anchor(&decoded_anchor) {
            None // GitHub #L10 / #L10-L20 on any file
        } else {
            Some("missing-anchor")
        }
    }
}

fn is_line_anchor(a: &str) -> bool {
    let rest = match a.strip_prefix('L') {
        Some(r) => r,
        None => return false,
    };
    let mut parts = rest.splitn(2, "-L");
    let first = parts.next().unwrap_or("");
    if first.is_empty() || !first.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(second) => !second.is_empty() && second.chars().all(|c| c.is_ascii_digit()),
    }
}

/// Check every Markdown file under the given files/directories.
pub fn check_paths(paths: &[PathBuf]) -> io::Result<Report> {
    let mut files = Vec::new();
    collect_files(paths, &mut files)?;
    files.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    files.dedup();

    let mut report = Report {
        files: files.len(),
        ..Default::default()
    };
    let mut checker = Checker {
        slug_cache: HashMap::new(),
    };

    for file in &files {
        let bytes = fs::read(file)?;
        let text = String::from_utf8_lossy(&bytes);
        let display = file.to_string_lossy().into_owned();

        let mut defs: HashMap<String, (String, usize)> = HashMap::new();
        let mut links: Vec<FoundLink> = Vec::new();
        for (line_no, line) in content_lines(&text) {
            if is_indented_code(&line) {
                continue;
            }
            if let Some((label, target)) = reference_def(&line) {
                defs.entry(label).or_insert((target, line_no));
                continue;
            }
            let stripped = strip_inline_code(&line);
            extract_from_line(&stripped, line_no, &mut links);
        }

        // Reference definitions are checked once, at the definition line.
        for (target, line_no) in defs.values() {
            report.links += 1;
            if let Some(reason) = checker.check_target(file, target) {
                report.broken.push(Broken {
                    file: display.clone(),
                    line: *line_no,
                    target: target.clone(),
                    reason: reason.to_string(),
                });
            }
        }
        for link in links {
            match &link.kind {
                LinkKind::Inline(target) => {
                    report.links += 1;
                    if let Some(reason) = checker.check_target(file, target) {
                        report.broken.push(Broken {
                            file: display.clone(),
                            line: link.line,
                            target: target.clone(),
                            reason: reason.to_string(),
                        });
                    }
                }
                LinkKind::Reference(label) => {
                    report.links += 1;
                    if !defs.contains_key(label) {
                        report.broken.push(Broken {
                            file: display.clone(),
                            line: link.line,
                            target: format!("[{}]", label),
                            reason: "undefined-reference".to_string(),
                        });
                    }
                }
                LinkKind::Shortcut(label) => {
                    if defs.contains_key(label) {
                        report.links += 1;
                    }
                    // undefined shortcut = plain bracketed text, not a link
                }
            }
        }
    }

    report.broken.sort_by(|a, b| {
        (&a.file, a.line, &a.target, &a.reason).cmp(&(&b.file, b.line, &b.target, &b.reason))
    });
    Ok(report)
}

/// Render the report exactly as the CLI prints it.
pub fn render(report: &Report) -> String {
    let mut out = String::new();
    for b in &report.broken {
        out.push_str(&format!("{}:{}: {} ({})\n", b.file, b.line, b.target, b.reason));
    }
    out.push_str(&format!(
        "checked {} files, {} links, {} broken\n",
        report.files,
        report.links,
        report.broken.len()
    ));
    out
}
