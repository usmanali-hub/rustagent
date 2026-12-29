use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Instant;

use glob_match::{is_glob_match, Error, Options, Pattern, Scratch};

fn m(pattern: &str, text: &str) -> bool {
    Pattern::compile(pattern)
        .unwrap_or_else(|e| panic!("pattern {pattern:?} should compile: {e}"))
        .is_match(text)
}

fn mp(pattern: &str, text: &str) -> bool {
    Pattern::compile_with_options(
        pattern,
        Options {
            literal_separator: true,
        },
    )
    .unwrap_or_else(|e| panic!("pattern {pattern:?} should compile: {e}"))
    .is_match(text)
}

#[test]
fn literal_exact_and_case_sensitive() {
    assert!(m("hello", "hello"));
    assert!(!m("hello", "hell"));
    assert!(!m("hello", "helloo"));
    assert!(!m("Hello", "hello"));
    assert!(m("src/main.rs", "src/main.rs"));
    assert!(!m("src/main.rs", "src/main.py"));
    assert_eq!(is_glob_match("a*c", "abbbc"), Ok(true));
}

#[test]
fn star_matches_any_sequence_including_slash_and_empty() {
    assert!(m("*", ""));
    assert!(m("*", "anything/at/all"));
    assert!(m("*.rs", "main.rs"));
    assert!(m("*.rs", ".rs"));
    assert!(m("*.rs", "src/deep/main.rs")); // default mode: * crosses /
    assert!(!m("*.rs", "main.py"));
    assert!(m("a*c", "ac"));
    assert!(m("a*c", "abbbc"));
    assert!(!m("a*c", "abbb"));
    assert!(m("*a*b*", "xxaybzz"));
    assert!(!m("*a*b*", "xxbyazz"));
}

#[test]
fn question_matches_exactly_one_char() {
    assert!(m("?", "a"));
    assert!(!m("?", ""));
    assert!(!m("?", "ab"));
    assert!(m("a?c", "abc"));
    assert!(!m("a?c", "ac"));
    assert!(m("?", "/")); // default mode
    assert!(m("file?.txt", "file1.txt"));
    assert!(!m("file?.txt", "file12.txt"));
}

#[test]
fn character_class_set_range_and_negation() {
    assert!(m("[abc]", "b"));
    assert!(!m("[abc]", "d"));
    assert!(!m("[abc]", "ab"));
    assert!(m("[a-z]", "q"));
    assert!(!m("[a-z]", "Q"));
    assert!(m("[a-zA-Z0-9_]", "_"));
    assert!(m("[!abc]", "d"));
    assert!(!m("[!abc]", "a"));
    assert!(m("[^abc]", "d")); // ^ negation, unlike fnmatch
    assert!(!m("[^abc]", "b"));
    assert!(m("[!a-z]", "5"));
    assert!(!m("[!a-z]", "m"));
    assert!(m("file[0-9].txt", "file7.txt"));
    assert!(!m("file[0-9].txt", "filex.txt"));
}

#[test]
fn class_edge_members_bracket_dash_and_star() {
    assert!(m("[]a]", "]")); // ] literal when first
    assert!(m("[]a]", "a"));
    assert!(!m("[]a]", "b"));
    assert!(m("[!]a]", "b"));
    assert!(!m("[!]a]", "]"));
    assert!(m("[a-]", "-")); // - literal when last
    assert!(m("[-a]", "-")); // - literal when first
    assert!(m("[-a]", "a"));
    assert!(!m("[-a]", "5")); // not the range '-'..'a'
    assert!(m("[a-c-e]", "-")); // - literal between a range and a member
    assert!(m("[a-c-e]", "e"));
    assert!(m("[--0]", ".")); // range '-'..'0'
    assert!(m("[[]", "[")); // [ literal inside a class
    assert!(m("[*?]", "*"));
    assert!(m("[*?]", "?"));
    assert!(!m("[*?]", "x"));
}

#[test]
fn escapes_make_metacharacters_literal() {
    assert!(m(r"\*", "*"));
    assert!(!m(r"\*", "anything"));
    assert!(m(r"\?", "?"));
    assert!(m(r"\[abc\]", "[abc]"));
    assert!(m(r"a\\b", r"a\b"));
    assert!(m(r"file\*.txt", "file*.txt"));
    assert!(!m(r"file\*.txt", "file1.txt"));
    assert!(m(r"[\]]", "]")); // escape inside a class
    assert!(m(r"[a\-c]", "-"));
    assert!(!m(r"[a\-c]", "b")); // not a range
    assert!(m(r"\a", "a")); // escaping an ordinary char is that char
}

#[test]
fn empty_pattern_and_empty_text() {
    assert!(m("", ""));
    assert!(!m("", "a"));
    assert!(!m("a", ""));
    assert!(m("*", ""));
    assert!(!m("?", ""));
    assert!(!m("[a]", ""));
    assert!(m("**", ""));
}

#[test]
fn globstar_leading_segment_matches_zero_or_more_dirs() {
    assert!(m("**/*.rs", "main.rs")); // zero directories
    assert!(m("**/*.rs", "src/main.rs"));
    assert!(m("**/*.rs", "a/b/c/main.rs"));
    assert!(!m("**/*.rs", "main.py"));
    assert!(!m("**/*.rs", "src/main.py"));
    assert!(m("**/foo", "foo"));
    assert!(!m("**/foo", "xfoo"));
    assert!(!m("**/foo", "foo/bar"));
}

#[test]
fn globstar_middle_segment() {
    assert!(m("a/**/b", "a/b")); // zero segments
    assert!(m("a/**/b", "a/x/b"));
    assert!(m("a/**/b", "a/x/y/b"));
    assert!(!m("a/**/b", "a/xb"));
    assert!(!m("a/**/b", "ab"));
    assert!(!m("a/**/b", "a/b/c"));
    assert!(!m("a/**/b", "x/a/b"));
    assert!(m("src/**/*.rs", "src/main.rs"));
    assert!(m("src/**/*.rs", "src/utils/helper.rs"));
}

#[test]
fn globstar_trailing_segment_and_bare() {
    assert!(m("a/**", "a"));
    assert!(m("a/**", "a/"));
    assert!(m("a/**", "a/x/y"));
    assert!(!m("a/**", "ab"));
    assert!(!m("a/**", "a-x"));
    assert!(m("**", ""));
    assert!(m("**", "a/b/c"));
    assert!(m("**", "plain"));
}

#[test]
fn globstar_only_as_complete_segment() {
    assert!(m("a**b", "axxb")); // not a segment: behaves like *
    assert!(m("a**b", "ab"));
    assert!(m("**a", "xxa"));
    assert!(m("a/**b", "a/xxb"));
    assert!(m("a/**b", "a/x/yb")); // collapsed to a/*b, and * crosses /
    assert!(!m("a/**b", "a/b/c"));
}

#[test]
fn repeated_globstar_segments_collapse() {
    assert!(m("a/**/**/b", "a/b"));
    assert!(m("a/**/**/b", "a/x/y/b"));
    assert!(m("a/**/**", "a"));
    assert!(m("a/**/**", "a/x"));
    assert!(m("**/**/b", "b"));
    assert!(m("**/**/b", "x/y/b"));
}

#[test]
fn three_or_more_stars_collapse_to_star() {
    assert!(m("a/***", "a/x/y")); // * crosses / in default mode
    assert!(m("a/***", "a/"));
    assert!(!m("a/***", "a")); // the slash is still required
    assert!(m("***.rs", "main.rs"));
    assert!(m("a****b", "axxb"));
}

#[test]
fn path_mode_star_question_class_stop_at_slash() {
    assert!(mp("src/*.rs", "src/main.rs"));
    assert!(!mp("src/*.rs", "src/utils/main.rs"));
    assert!(mp("*.rs", "main.rs"));
    assert!(!mp("*.rs", "src/main.rs"));
    assert!(!mp("a?c", "a/c"));
    assert!(mp("a?c", "abc"));
    assert!(!mp("[!a]", "/")); // class never matches / in path mode
    assert!(!mp("[/]", "/"));
    assert!(mp("src/main.rs", "src/main.rs")); // literal / still matches
}

#[test]
fn path_mode_globstar_still_crosses() {
    assert!(mp("src/**/*.rs", "src/main.rs"));
    assert!(mp("src/**/*.rs", "src/utils/helper.rs"));
    assert!(mp("**/*.rs", "main.rs"));
    assert!(mp("**/*.rs", "a/b/main.rs"));
    assert!(mp("a/**", "a"));
    assert!(mp("a/**", "a/x/y"));
    assert!(!mp("a/*", "a/x/y"));
    assert!(mp("a/*", "a/x"));
}

#[test]
fn braces_are_literal_no_expansion() {
    assert!(m("{a,b}", "{a,b}"));
    assert!(!m("{a,b}", "a"));
    assert!(!m("{a,b}", "b"));
    assert!(m("file.{rs,py}", "file.{rs,py}"));
}

#[test]
fn unicode_is_char_based_not_byte_or_grapheme() {
    assert!(m("caf?", "café"));
    assert!(m("?", "🦀"));
    assert!(!m("?", "🦀🦀"));
    assert!(m("[α-ω]", "λ"));
    assert!(!m("[α-ω]", "Ω"));
    assert!(m("*🦀*", "a🦀b"));
    // A flag is two scalar values, so one ? is not enough.
    assert!(!m("?", "🇵🇰"));
    assert!(m("??", "🇵🇰"));
}

#[test]
fn invalid_patterns_are_clean_errors() {
    assert_eq!(
        Pattern::compile("[abc").unwrap_err(),
        Error::UnterminatedClass { position: 0 }
    );
    assert_eq!(
        Pattern::compile("a[bc").unwrap_err(),
        Error::UnterminatedClass { position: 1 }
    );
    // ] is a literal first member, so these never close.
    assert!(matches!(
        Pattern::compile("[]"),
        Err(Error::UnterminatedClass { .. })
    ));
    assert!(matches!(
        Pattern::compile("[!]"),
        Err(Error::UnterminatedClass { .. })
    ));
    assert_eq!(
        Pattern::compile("[z-a]").unwrap_err(),
        Error::InvalidRange {
            position: 0,
            lo: 'z',
            hi: 'a'
        }
    );
    assert!(matches!(
        Pattern::compile("ok[b-a]"),
        Err(Error::InvalidRange { position: 2, .. })
    ));
    assert_eq!(
        Pattern::compile(r"abc\").unwrap_err(),
        Error::TrailingEscape { position: 3 }
    );
    assert!(Pattern::compile("[]a]").is_ok());
    assert!(Pattern::compile("[a-]").is_ok());
}

#[test]
fn pathological_pattern_stays_fast() {
    // Exponential for a naive recursive matcher; DP is tokens x chars.
    let pattern = Pattern::compile("*a*a*a*a*a*a*a*a*a*a*b").unwrap();
    let text = "a".repeat(100_000);
    let start = Instant::now();
    assert!(!pattern.is_match(&text));
    assert!(
        start.elapsed().as_secs() < 2,
        "pathological match took {:?}",
        start.elapsed()
    );
    let matching = format!("{}b", "a".repeat(100_000));
    assert!(pattern.is_match(&matching));
}

/// A textbook naive recursive wildcard matcher (for `*` and literals
/// only), with a fuel budget so the test can show it blowing up on a
/// small case instead of hanging.
fn naive(pattern: &[char], text: &[char], fuel: &mut u64) -> Option<bool> {
    if *fuel == 0 {
        return None;
    }
    *fuel -= 1;
    match pattern.first() {
        None => Some(text.is_empty()),
        Some('*') => {
            for skip in 0..=text.len() {
                match naive(&pattern[1..], &text[skip..], fuel) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => return None,
                }
            }
            Some(false)
        }
        Some(&c) => {
            if text.first() == Some(&c) {
                naive(&pattern[1..], &text[1..], fuel)
            } else {
                Some(false)
            }
        }
    }
}

#[test]
fn naive_recursive_matcher_blows_up_where_dp_does_not() {
    let pattern_text = "*a*a*a*a*a*b";
    let text = "a".repeat(40);
    let pattern_chars: Vec<char> = pattern_text.chars().collect();
    let text_chars: Vec<char> = text.chars().collect();
    let mut fuel = 200_000u64;
    // The naive matcher cannot finish this small case within the fuel
    // budget; the DP matcher answers instantly and correctly.
    assert_eq!(naive(&pattern_chars, &text_chars, &mut fuel), None);
    assert!(!m(pattern_text, &text));
    assert!(m(pattern_text, &format!("{text}b")));
}

#[test]
fn scratch_reuse_across_lengths() {
    let pattern = Pattern::compile("src/*.rs").unwrap();
    let mut scratch = Scratch::new();
    assert!(pattern.matches_with_scratch("src/main.rs", &mut scratch));
    assert!(!pattern.matches_with_scratch("x", &mut scratch));
    assert!(pattern.matches_with_scratch(
        "src/a/very/long/path/that/keeps/going.rs",
        &mut scratch
    ));
    assert!(!pattern.matches_with_scratch("", &mut scratch));
    assert!(pattern.matches_with_scratch("src/.rs", &mut scratch));
}

#[test]
fn interior_literal_prefilter_keeps_semantics() {
    // "test" is an interior literal run; the prefilter must reject only
    // true non-matches.
    assert!(m("*test*.rs", "src/test_main.rs"));
    assert!(m("*test*.rs", "test.rs"));
    assert!(!m("*test*.rs", "src/main.rs"));
    assert!(!m("*test*.rs", "src/test_main.py"));
    assert!(!m("*test*.rs", "tes.rs"));
}

// ---- CLI tests ----

fn run_cli(args: &[&str], stdin: &str) -> (i32, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_glob-match"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn glob-match");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait");
    (
        output.status.code().expect("exit code"),
        String::from_utf8(output.stdout).expect("stdout utf8"),
        String::from_utf8(output.stderr).expect("stderr utf8"),
    )
}

#[test]
fn cli_stdin_match_exit_0() {
    let (code, out, _) = run_cli(&["*.rs"], "main.rs\nmain.py\nlib.rs\n");
    assert_eq!(code, 0);
    assert_eq!(out, "main.rs\nlib.rs\n");
}

#[test]
fn cli_no_match_exit_1() {
    let (code, out, _) = run_cli(&["*.rs"], "main.py\nREADME.md\n");
    assert_eq!(code, 1);
    assert_eq!(out, "");
}

#[test]
fn cli_invalid_pattern_exit_2_no_panic() {
    let (code, out, err) = run_cli(&["[abc"], "abc\n");
    assert_eq!(code, 2);
    assert_eq!(out, "");
    assert!(err.contains("invalid pattern"), "stderr: {err}");
    assert!(!err.contains("panic"), "stderr: {err}");
}

#[test]
fn cli_missing_file_exit_2() {
    let (code, _, err) = run_cli(&["*.rs", "/nonexistent/glob-match-nope.txt"], "");
    assert_eq!(code, 2);
    assert!(err.contains("glob-match-nope"), "stderr: {err}");
}

#[test]
fn cli_usage_error_exit_2_and_help_exit_0() {
    let (code, _, _) = run_cli(&[], "");
    assert_eq!(code, 2);
    let (code, out, _) = run_cli(&["--help"], "");
    assert_eq!(code, 0);
    assert!(out.contains("usage: glob-match"));
    let (code, _, _) = run_cli(&["--bogus", "*.rs"], "");
    assert_eq!(code, 2);
}

#[test]
fn cli_count_invert_quiet() {
    let input = "a.rs\nb.py\nc.rs\n";
    let (code, out, _) = run_cli(&["-c", "*.rs"], input);
    assert_eq!((code, out.as_str()), (0, "2\n"));
    let (code, out, _) = run_cli(&["-v", "*.rs"], input);
    assert_eq!((code, out.as_str()), (0, "b.py\n"));
    let (code, out, _) = run_cli(&["-q", "*.rs"], input);
    assert_eq!((code, out.as_str()), (0, ""));
    let (code, out, _) = run_cli(&["-q", "*.go"], input);
    assert_eq!((code, out.as_str()), (1, ""));
    let (code, out, _) = run_cli(&["-cv", "*.rs"], input);
    assert_eq!((code, out.as_str()), (0, "1\n"));
}

#[test]
fn cli_path_flag_and_dash_pattern() {
    let input = "src/main.rs\nsrc/utils/helper.rs\n";
    let (code, out, _) = run_cli(&["--path", "src/*.rs"], input);
    assert_eq!((code, out.as_str()), (0, "src/main.rs\n"));
    let (code, out, _) = run_cli(&["--", "-foo*"], "-foobar\nbar\n");
    assert_eq!((code, out.as_str()), (0, "-foobar\n"));
}

#[test]
fn cli_multiple_files_prefixed() {
    let dir = std::env::temp_dir().join(format!("glob-match-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.txt");
    let b = dir.join("b.txt");
    std::fs::write(&a, "one.rs\ntwo.py\n").unwrap();
    std::fs::write(&b, "three.rs\n").unwrap();
    let (code, out, _) = run_cli(
        &["*.rs", a.to_str().unwrap(), b.to_str().unwrap()],
        "",
    );
    assert_eq!(code, 0);
    assert_eq!(
        out,
        format!("{}:one.rs\n{}:three.rs\n", a.display(), b.display())
    );
    let (code, out, _) = run_cli(
        &["-c", "*.rs", a.to_str().unwrap(), b.to_str().unwrap()],
        "",
    );
    assert_eq!(code, 0);
    assert_eq!(out, format!("{}:1\n{}:1\n", a.display(), b.display()));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cli_dir_and_recursive() {
    let dir = std::env::temp_dir().join(format!("glob-match-dir-{}", std::process::id()));
    let sub = dir.join("src").join("utils");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(dir.join("main.rs"), "").unwrap();
    std::fs::write(dir.join("README.md"), "").unwrap();
    std::fs::write(dir.join("src").join("lib.rs"), "").unwrap();
    std::fs::write(sub.join("helper.rs"), "").unwrap();

    let (code, out, _) = run_cli(&["--dir", dir.to_str().unwrap(), "*.rs"], "");
    assert_eq!((code, out.as_str()), (0, "main.rs\n"));

    let (code, out, _) = run_cli(&["--dir", dir.to_str().unwrap(), "-r", "**/*.rs"], "");
    assert_eq!(code, 0);
    assert_eq!(out, "main.rs\nsrc/lib.rs\nsrc/utils/helper.rs\n");

    let (code, out, _) = run_cli(
        &["--dir", dir.to_str().unwrap(), "-r", "--path", "src/*.rs"],
        "",
    );
    assert_eq!((code, out.as_str()), (0, "src/lib.rs\n"));

    let (code, _, _) = run_cli(&["--dir", "/nonexistent/glob-match-dir", "*.rs"], "");
    assert_eq!(code, 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cli_crlf_and_no_trailing_newline() {
    let (code, out, _) = run_cli(&["*.rs"], "main.rs\r\nlib.rs");
    assert_eq!(code, 0);
    assert_eq!(out, "main.rs\nlib.rs\n");
}
