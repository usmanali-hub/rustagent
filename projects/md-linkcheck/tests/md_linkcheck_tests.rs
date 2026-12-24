use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use md_linkcheck::{check_paths, heading_slugs, percent_decode, slugify};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("md-linkcheck-test-{}-{}", std::process::id(), n));
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }
    fn check(&self) -> md_linkcheck::Report {
        check_paths(std::slice::from_ref(&self.0)).unwrap()
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn slug_github_rules() {
    assert_eq!(slugify("Hello, World!"), "hello-world");
    assert_eq!(slugify("What's new in v2.0?"), "whats-new-in-v20");
    assert_eq!(slugify("snake_case and-dash"), "snake_case-and-dash");
    assert_eq!(slugify("C++ & Rust"), "c--rust");
}

#[test]
fn percent_decode_cases() {
    assert_eq!(percent_decode("my%20file.md"), "my file.md");
    assert_eq!(percent_decode("a+b.md"), "a+b.md");
    assert_eq!(percent_decode("100%.md"), "100%.md");
    assert_eq!(percent_decode("%zz"), "%zz");
}

#[test]
fn duplicate_headings_get_suffixes() {
    let slugs = heading_slugs("# Intro\n\n## Intro\n\n# Intro\n");
    assert!(slugs.contains("intro"));
    assert!(slugs.contains("intro-1"));
    assert!(slugs.contains("intro-2"));
}

#[test]
fn setext_and_atx_headings() {
    let slugs = heading_slugs("Title Here\n==========\n\n## Sub Section ##\n\nNot a heading\n\n---\n");
    assert!(slugs.contains("title-here"));
    assert!(slugs.contains("sub-section"));
    assert_eq!(slugs.len(), 2);
}

#[test]
fn valid_relative_and_anchor_links() {
    let d = TempDir::new();
    d.write("a.md", "# Top\n\n[go](b.md#hello-world) [self](#top) [ext](https://example.com/x) [mail](mailto:a@b.c)\n");
    d.write("b.md", "# Hello, World!\n");
    let r = d.check();
    assert_eq!(r.files, 2);
    assert_eq!(r.links, 4);
    assert!(r.broken.is_empty(), "{:?}", r.broken);
}

#[test]
fn missing_file_reported_with_line() {
    let d = TempDir::new();
    d.write("a.md", "# T\n\n[bad](nope.md)\n");
    let r = d.check();
    assert_eq!(r.broken.len(), 1);
    assert_eq!(r.broken[0].line, 3);
    assert_eq!(r.broken[0].target, "nope.md");
    assert_eq!(r.broken[0].reason, "missing-file");
}

#[test]
fn missing_anchor_in_other_and_same_file() {
    let d = TempDir::new();
    d.write("a.md", "# Top\n\n[x](b.md#nope) [y](#alsono)\n");
    d.write("b.md", "# Real\n");
    let r = d.check();
    assert_eq!(r.broken.len(), 2);
    assert!(r.broken.iter().all(|b| b.reason == "missing-anchor"));
}

#[test]
fn code_fence_and_inline_code_ignored() {
    let d = TempDir::new();
    d.write("a.md", "# T\n\n```md\n[bad](nope.md)\n```\n\n`[also bad](nope2.md)` and `` [x](y.md) ``\n\n    [indented](nope3.md)\n");
    let r = d.check();
    assert_eq!(r.links, 0);
    assert!(r.broken.is_empty());
}

#[test]
fn tilde_fence_and_unclosed_fence() {
    let d = TempDir::new();
    d.write("a.md", "~~~\n[bad](nope.md)\n~~~~\n[ok](#t)\n# T\n```\n[bad2](nope.md)\n");
    let r = d.check();
    assert_eq!(r.links, 1);
    assert!(r.broken.is_empty(), "{:?}", r.broken);
}

#[test]
fn reference_links_full_collapsed_shortcut() {
    let d = TempDir::new();
    d.write("a.md", "[full][r1] [collapsed][] [shortcut] [plain brackets]\n\n[r1]: b.md\n[collapsed]: b.md\n[shortcut]: b.md\n");
    d.write("b.md", "# B\n");
    let r = d.check();
    // 3 usages + 3 definitions; plain brackets not a link
    assert_eq!(r.links, 6);
    assert!(r.broken.is_empty(), "{:?}", r.broken);
}

#[test]
fn undefined_reference_is_broken() {
    let d = TempDir::new();
    d.write("a.md", "[x][missing-label]\n");
    let r = d.check();
    assert_eq!(r.broken.len(), 1);
    assert_eq!(r.broken[0].reason, "undefined-reference");
    assert_eq!(r.broken[0].target, "[missing-label]");
}

#[test]
fn broken_reference_definition_checked_once() {
    let d = TempDir::new();
    d.write("a.md", "[x][r] and [y][r]\n\n[r]: gone.md\n");
    let r = d.check();
    assert_eq!(r.broken.len(), 1);
    assert_eq!(r.broken[0].line, 3);
    assert_eq!(r.broken[0].reason, "missing-file");
}

#[test]
fn images_titles_and_angle_targets() {
    let d = TempDir::new();
    d.write("a.md", "![alt](img.png \"a title\") [x](<my file.md>) [y](b.md 'title')\n");
    d.write("img.png", "not really png");
    d.write("my file.md", "# M\n");
    d.write("b.md", "# B\n");
    let r = d.check();
    assert_eq!(r.links, 3);
    assert!(r.broken.is_empty(), "{:?}", r.broken);
}

#[test]
fn url_encoded_and_parent_traversal() {
    let d = TempDir::new();
    d.write("sub/deep/a.md", "[up](../../my%20file.md#hello-world) [dot](./../b.md)\n");
    d.write("my file.md", "# Hello World\n");
    d.write("sub/b.md", "# B\n");
    let r = d.check();
    assert!(r.broken.is_empty(), "{:?}", r.broken);
}

#[test]
fn traversal_to_missing_is_broken() {
    let d = TempDir::new();
    d.write("sub/a.md", "[up](../gone.md)\n");
    let r = d.check();
    assert_eq!(r.broken.len(), 1);
    assert_eq!(r.broken[0].reason, "missing-file");
}

#[test]
fn directory_target_and_line_anchor() {
    let d = TempDir::new();
    d.write("a.md", "[dir](sub/) [code](main.rs#L10-L20) [bad](sub/#nope)\n");
    d.write("sub/b.md", "# B\n");
    d.write("main.rs", "fn main() {}\n");
    let r = d.check();
    assert_eq!(r.broken.len(), 1);
    assert_eq!(r.broken[0].target, "sub/#nope");
    assert_eq!(r.broken[0].reason, "missing-anchor");
}

#[test]
fn frontmatter_and_footnotes_ignored() {
    let d = TempDir::new();
    d.write("a.md", "---\ntitle: [not](a-link.md)\n---\n# T\n\nText[^1] and [ok](#t).\n\n[^1]: footnote [also not checked as def](gone.md)\n");
    let r = d.check();
    // footnote definition line is scanned as normal text: its inline link counts
    assert_eq!(r.broken.len(), 1);
    assert_eq!(r.broken[0].target, "gone.md");
}

#[test]
fn escaped_brackets_not_links() {
    let d = TempDir::new();
    d.write("a.md", "\\[not a link](gone.md) [real](#t)\n# T\n");
    let r = d.check();
    assert_eq!(r.links, 1);
    assert!(r.broken.is_empty());
}

#[test]
fn nested_brackets_in_link_text() {
    let d = TempDir::new();
    d.write("a.md", "[see [inner] section](b.md)\n");
    d.write("b.md", "# B\n");
    let r = d.check();
    assert_eq!(r.links, 1);
    assert!(r.broken.is_empty());
}

#[test]
fn recursive_scan_skips_git_and_target() {
    let d = TempDir::new();
    d.write("a.md", "# A\n");
    d.write("sub/b.markdown", "# B\n");
    d.write(".git/c.md", "[bad](gone.md)\n");
    d.write("target/d.md", "[bad](gone.md)\n");
    d.write("notes.txt", "[bad](gone.md)\n");
    let r = d.check();
    assert_eq!(r.files, 2);
    assert!(r.broken.is_empty());
}

#[test]
fn query_string_stripped_for_file_check() {
    let d = TempDir::new();
    d.write("a.md", "[x](b.md?plain=1#real)\n");
    d.write("b.md", "# Real\n");
    let r = d.check();
    assert!(r.broken.is_empty(), "{:?}", r.broken);
}

#[test]
fn heading_with_link_and_code_slug() {
    let slugs = heading_slugs("## Using `cargo test` and [links](x.md)\n");
    assert!(slugs.contains("using-cargo-test-and-links"), "{:?}", slugs);
}
