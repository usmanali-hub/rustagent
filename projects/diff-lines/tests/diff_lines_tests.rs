use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use diff_lines::{diff, edit_count, is_binary, split_lines, unified_diff, Op};

// ---------- helpers ----------

/// Deterministic xorshift64* so property tests are reproducible.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn lines_of(data: &[u8]) -> Vec<&[u8]> {
    split_lines(data)
}

/// Apply ops the way a patch consumer would, verifying that ops consume
/// `a` and `b` strictly in order and exactly once. Returns the rebuilt
/// bytes, which must equal `b`'s bytes for a correct diff.
fn reconstruct(a: &[&[u8]], b: &[&[u8]], ops: &[Op]) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut next_a, mut next_b) = (0usize, 0usize);
    for op in ops {
        match *op {
            Op::Equal { a: ai, b: bi } => {
                assert_eq!(ai, next_a, "Equal a index out of order");
                assert_eq!(bi, next_b, "Equal b index out of order");
                assert_eq!(a[ai], b[bi], "Equal on different lines");
                out.extend_from_slice(b[bi]);
                next_a += 1;
                next_b += 1;
            }
            Op::Delete { a: ai } => {
                assert_eq!(ai, next_a, "Delete a index out of order");
                next_a += 1;
            }
            Op::Insert { b: bi } => {
                assert_eq!(bi, next_b, "Insert b index out of order");
                out.extend_from_slice(b[bi]);
                next_b += 1;
            }
        }
    }
    assert_eq!(next_a, a.len(), "ops did not consume all of a");
    assert_eq!(next_b, b.len(), "ops did not consume all of b");
    out
}

fn check_reconstructs(a_data: &[u8], b_data: &[u8]) -> Vec<Op> {
    let a = lines_of(a_data);
    let b = lines_of(b_data);
    let ops = diff(&a, &b);
    assert_eq!(
        reconstruct(&a, &b, &ops),
        b_data,
        "diff does not reconstruct b\na={a_data:?}\nb={b_data:?}\nops={ops:?}"
    );
    ops
}

/// Brute-force LCS length, the minimality oracle for small inputs:
/// minimal edit count = n + m - 2 * LCS.
fn lcs_len(a: &[&[u8]], b: &[&[u8]]) -> usize {
    let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    dp[0][0]
}

fn random_file(rng: &mut Rng, alphabet: &[&[u8]], max_lines: usize) -> Vec<u8> {
    let count = rng.below(max_lines + 1);
    let mut data = Vec::new();
    for i in 0..count {
        data.extend_from_slice(alphabet[rng.below(alphabet.len())]);
        // Mostly newline-terminated; sometimes the file just ends.
        if i + 1 < count || rng.below(4) != 0 {
            data.push(b'\n');
        }
    }
    data
}

// ---------- split_lines ----------

#[test]
fn split_lines_edges() {
    assert_eq!(split_lines(b""), Vec::<&[u8]>::new());
    assert_eq!(split_lines(b"a\n"), vec![&b"a\n"[..]]);
    assert_eq!(split_lines(b"a"), vec![&b"a"[..]]);
    assert_eq!(split_lines(b"\n"), vec![&b"\n"[..]]);
    assert_eq!(split_lines(b"a\n\n"), vec![&b"a\n"[..], &b"\n"[..]]);
    assert_eq!(split_lines(b"a\nb"), vec![&b"a\n"[..], &b"b"[..]]);
    assert_eq!(split_lines(b"a\r\nb\r\n"), vec![&b"a\r\n"[..], &b"b\r\n"[..]]);
}

#[test]
fn is_binary_detects_nul() {
    assert!(is_binary(b"a\0b"));
    assert!(!is_binary(b"plain text\n"));
    assert!(!is_binary(b""));
}

// ---------- basic diffs ----------

#[test]
fn identical_files_have_no_edits_and_empty_unified() {
    let ops = check_reconstructs(b"one\ntwo\nthree\n", b"one\ntwo\nthree\n");
    assert_eq!(edit_count(&ops), 0);
    assert!(unified_diff(b"one\ntwo\n", b"one\ntwo\n", "a", "b", 3).is_empty());
    assert!(unified_diff(b"", b"", "a", "b", 3).is_empty());
}

#[test]
fn empty_to_nonempty_is_all_insertions() {
    let ops = check_reconstructs(b"", b"x\ny\n");
    assert_eq!(ops, vec![Op::Insert { b: 0 }, Op::Insert { b: 1 }]);
    let out = unified_diff(b"", b"x\ny\n", "a", "b", 3);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a\n+++ b\n@@ -0,0 +1,2 @@\n+x\n+y\n"
    );
}

#[test]
fn nonempty_to_empty_is_all_deletions() {
    let ops = check_reconstructs(b"x\ny\n", b"");
    assert_eq!(ops, vec![Op::Delete { a: 0 }, Op::Delete { a: 1 }]);
    let out = unified_diff(b"x\ny\n", b"", "a", "b", 3);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a\n+++ b\n@@ -1,2 +0,0 @@\n-x\n-y\n"
    );
}

#[test]
fn single_line_change_exact_output() {
    let out = unified_diff(b"one\ntwo\nthree\n", b"one\nTWO\nthree\n", "a.txt", "b.txt", 3);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a.txt\n+++ b.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n"
    );
}

#[test]
fn totally_different_small_files() {
    // D = n + m here: the trace-window clamp at k = -max is exercised.
    let ops = check_reconstructs(b"a\nb\n", b"c\nd\ne\n");
    assert_eq!(edit_count(&ops), 5);
    let ops = check_reconstructs(b"a\n", b"b\n");
    assert_eq!(edit_count(&ops), 2);
}

#[test]
fn insertion_in_middle_and_at_edges() {
    check_reconstructs(b"a\nc\n", b"a\nb\nc\n");
    check_reconstructs(b"b\nc\n", b"a\nb\nc\n");
    check_reconstructs(b"a\nb\n", b"a\nb\nc\n");
    let out = unified_diff(b"a\nc\n", b"a\nb\nc\n", "a", "b", 3);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a\n+++ b\n@@ -1,2 +1,3 @@\n a\n+b\n c\n"
    );
}

#[test]
fn repeated_lines_diff_minimally() {
    // Classic ambiguity: many optimal scripts; any is fine, but the
    // edit count must be the minimum.
    let a = b"x\nx\nx\n";
    let b = b"x\nx\n";
    let ops = check_reconstructs(a, b);
    assert_eq!(edit_count(&ops), 1);
    let ops = check_reconstructs(b"a\nb\na\nb\na\n", b"b\na\nb\na\nb\n");
    assert_eq!(edit_count(&ops), 2);
}

// ---------- no-newline-at-EOF ----------

#[test]
fn missing_final_newline_is_a_difference() {
    let out = unified_diff(b"one\ntwo", b"one\ntwo\n", "a", "b", 3);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a\n+++ b\n@@ -1,2 +1,2 @@\n one\n-two\n\\ No newline at end of file\n+two\n"
    );
    check_reconstructs(b"one\ntwo", b"one\ntwo\n");
    check_reconstructs(b"one\ntwo\n", b"one\ntwo");
}

#[test]
fn both_missing_final_newline() {
    let out = unified_diff(b"one\ntwo", b"one\nTWO", "a", "b", 3);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a\n+++ b\n@@ -1,2 +1,2 @@\n one\n-two\n\\ No newline at end of file\n+TWO\n\\ No newline at end of file\n"
    );
    // Identical unterminated files are identical.
    assert!(unified_diff(b"one\ntwo", b"one\ntwo", "a", "b", 3).is_empty());
}

#[test]
fn crlf_is_part_of_the_line() {
    // CRLF vs LF is a real difference, and the \r survives into output.
    let out = unified_diff(b"one\r\ntwo\r\n", b"one\ntwo\n", "a", "b", 3);
    assert_eq!(
        out,
        b"--- a\n+++ b\n@@ -1,2 +1,2 @@\n-one\r\n-two\r\n+one\n+two\n".to_vec()
    );
    check_reconstructs(b"one\r\ntwo\r\n", b"one\ntwo\n");
}

// ---------- hunks and context ----------

#[test]
fn context_zero_gives_bare_changes() {
    let out = unified_diff(b"1\n2\n3\n4\n5\n", b"1\n2\nX\n4\n5\n", "a", "b", 0);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a\n+++ b\n@@ -3 +3 @@\n-3\n+X\n"
    );
}

#[test]
fn single_line_hunk_omits_count_one() {
    let out = unified_diff(b"only\n", b"changed\n", "a", "b", 3);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a\n+++ b\n@@ -1 +1 @@\n-only\n+changed\n"
    );
}

#[test]
fn distant_changes_make_separate_hunks() {
    let mut a = String::new();
    for i in 1..=30 {
        a.push_str(&format!("line{i}\n"));
    }
    let b = a.replace("line2\n", "LINE2\n").replace("line29\n", "LINE29\n");
    let out = String::from_utf8(unified_diff(a.as_bytes(), b.as_bytes(), "a", "b", 3)).unwrap();
    assert_eq!(out.matches("@@").count(), 4, "expected two hunks:\n{out}");
    assert!(out.contains("@@ -1,5 +1,5 @@"), "{out}");
    assert!(out.contains("@@ -26,5 +26,5 @@"), "{out}");
}

#[test]
fn close_changes_merge_into_one_hunk() {
    // Changes 6 lines apart with context 3: context windows touch, so
    // one hunk (same merging rule as diff -u).
    let mut a = String::new();
    for i in 1..=20 {
        a.push_str(&format!("line{i}\n"));
    }
    let b = a.replace("line5\n", "LINE5\n").replace("line11\n", "LINE11\n");
    let out = String::from_utf8(unified_diff(a.as_bytes(), b.as_bytes(), "a", "b", 3)).unwrap();
    assert_eq!(out.matches("@@").count(), 2, "expected one hunk:\n{out}");
    // A gap of 7 unchanged lines (line5 to line13) exceeds 2*context,
    // so the windows no longer touch: two hunks. (A gap of exactly 6
    // still merges, as in diff -u.)
    let b = a.replace("line5\n", "LINE5\n").replace("line13\n", "LINE13\n");
    let out = String::from_utf8(unified_diff(a.as_bytes(), b.as_bytes(), "a", "b", 3)).unwrap();
    assert_eq!(out.matches("@@").count(), 4, "expected two hunks:\n{out}");
}

#[test]
fn context_clips_at_file_boundaries() {
    let out = unified_diff(b"1\n2\n3\n", b"X\n2\n3\n", "a", "b", 10);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a\n+++ b\n@@ -1,3 +1,3 @@\n-1\n+X\n 2\n 3\n"
    );
}

#[test]
fn insertion_at_start_header_counts() {
    let out = unified_diff(b"b\nc\n", b"a\nb\nc\n", "a", "b", 0);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a\n+++ b\n@@ -0,0 +1 @@\n+a\n"
    );
    let out = unified_diff(b"a\nb\nc\n", b"b\nc\n", "a", "b", 0);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "--- a\n+++ b\n@@ -1 +0,0 @@\n-a\n"
    );
}

// ---------- property tests: reconstruction + minimality ----------

#[test]
fn random_small_cases_reconstruct_and_are_minimal() {
    // Tiny alphabet forces heavy line repetition and ambiguous scripts;
    // sizes keep every segment in the exact Myers core, so minimality
    // must hold against the brute-force LCS oracle.
    let alphabet: Vec<&[u8]> = vec![b"a", b"b", b"c", b""];
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for case in 0..2_000 {
        let a_data = random_file(&mut rng, &alphabet, 24);
        let b_data = random_file(&mut rng, &alphabet, 24);
        let a = lines_of(&a_data);
        let b = lines_of(&b_data);
        let ops = diff(&a, &b);
        assert_eq!(
            reconstruct(&a, &b, &ops),
            b_data,
            "case {case}: reconstruction failed"
        );
        assert_eq!(
            edit_count(&ops),
            a.len() + b.len() - 2 * lcs_len(&a, &b),
            "case {case}: not minimal\na={a_data:?}\nb={b_data:?}"
        );
    }
}

#[test]
fn random_medium_cases_reconstruct_and_are_minimal() {
    let alphabet: Vec<&[u8]> = (0..40)
        .map(|i| Box::leak(format!("line-{i}").into_bytes().into_boxed_slice()) as &[u8])
        .collect();
    let mut rng = Rng(0xfeed_face_0000_0001);
    for case in 0..300 {
        let a_data = random_file(&mut rng, &alphabet, 120);
        // Derive b from a with random edits, like a real file change.
        let mut b_lines: Vec<Vec<u8>> = lines_of(&a_data)
            .iter()
            .map(|line| line.to_vec())
            .collect();
        for _ in 0..rng.below(20) {
            match rng.below(3) {
                0 if !b_lines.is_empty() => {
                    let idx = rng.below(b_lines.len());
                    b_lines.remove(idx);
                }
                1 => {
                    let idx = rng.below(b_lines.len() + 1);
                    let mut line = alphabet[rng.below(alphabet.len())].to_vec();
                    line.push(b'\n');
                    b_lines.insert(idx, line);
                }
                _ if !b_lines.is_empty() => {
                    let idx = rng.below(b_lines.len());
                    let mut line = alphabet[rng.below(alphabet.len())].to_vec();
                    line.push(b'\n');
                    b_lines[idx] = line;
                }
                _ => {}
            }
        }
        let b_data: Vec<u8> = b_lines.concat();
        let a = lines_of(&a_data);
        let b = lines_of(&b_data);
        let ops = diff(&a, &b);
        assert_eq!(
            reconstruct(&a, &b, &ops),
            b_data,
            "case {case}: reconstruction failed"
        );
        assert_eq!(
            edit_count(&ops),
            a.len() + b.len() - 2 * lcs_len(&a, &b),
            "case {case}: not minimal"
        );
    }
}

#[test]
fn random_unified_output_always_reconstructs_via_ops() {
    // Unified rendering must be empty exactly when inputs are equal.
    let alphabet: Vec<&[u8]> = vec![b"x", b"y", b"z"];
    let mut rng = Rng(0x0bad_5eed_0bad_5eed);
    for _ in 0..500 {
        let a_data = random_file(&mut rng, &alphabet, 30);
        let b_data = random_file(&mut rng, &alphabet, 30);
        let out = unified_diff(&a_data, &b_data, "a", "b", 3);
        assert_eq!(out.is_empty(), a_data == b_data);
        check_reconstructs(&a_data, &b_data);
    }
}

// ---------- large-file paths ----------

#[test]
fn large_unique_file_with_scattered_edits_uses_anchors() {
    // 20k unique lines, edits scattered: the anchor path must find a
    // near-minimal script and reconstruct exactly.
    let mut a = String::new();
    for i in 0..20_000 {
        a.push_str(&format!("line {i} payload\n"));
    }
    let mut b = String::new();
    let mut expected_edits = 0usize;
    for i in 0..20_000 {
        if i % 1_000 == 999 {
            expected_edits += 1; // deletion
            continue;
        }
        if i % 500 == 250 {
            b.push_str(&format!("line {i} CHANGED\n"));
            expected_edits += 2; // delete + insert
        } else {
            b.push_str(&format!("line {i} payload\n"));
        }
        if i % 2_000 == 1_000 {
            b.push_str("inserted extra line\n");
            expected_edits += 1;
        }
    }
    let ops = check_reconstructs(a.as_bytes(), b.as_bytes());
    assert_eq!(edit_count(&ops), expected_edits);
}

#[test]
fn large_totally_different_files_fall_back_and_reconstruct() {
    // No common lines at all, well past the exact-core size: anchors
    // are empty, the capped Myers core gives up, delete-all +
    // insert-all is the (here optimal) result.
    let mut a = String::new();
    let mut b = String::new();
    for i in 0..5_000 {
        a.push_str(&format!("alpha {i}\n"));
        b.push_str(&format!("beta {i}\n"));
    }
    let ops = check_reconstructs(a.as_bytes(), b.as_bytes());
    assert_eq!(edit_count(&ops), 10_000);
}

#[test]
fn large_repetitive_file_with_small_change_stays_exact() {
    // No unique lines (two alternating lines), so no anchors; the
    // capped Myers core still completes because D is tiny.
    let mut a = String::new();
    for i in 0..5_000 {
        a.push_str(if i % 2 == 0 { "x\n" } else { "y\n" });
    }
    let mut b = a.clone();
    b.replace_range(2_500 * 2..2_500 * 2 + 1, "z");
    let ops = check_reconstructs(a.as_bytes(), b.as_bytes());
    assert_eq!(edit_count(&ops), 2);
}

#[test]
fn moved_block_reconstructs() {
    // A block moved from top to bottom: anchors + LIS must keep the
    // script valid (minimality is not claimed on the anchor path).
    let mut a = String::new();
    for i in 0..3_000 {
        a.push_str(&format!("row {i}\n"));
    }
    let a_lines: Vec<&str> = a.lines().collect();
    let mut b = String::new();
    for line in &a_lines[500..] {
        b.push_str(line);
        b.push('\n');
    }
    for line in &a_lines[..500] {
        b.push_str(line);
        b.push('\n');
    }
    check_reconstructs(a.as_bytes(), b.as_bytes());
}

// ---------- CLI ----------

fn temp_file(name: &str, contents: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "diff-lines-test-{}-{name}",
        std::process::id()
    ));
    fs::write(&path, contents).unwrap();
    path
}

fn run_cli(args: &[&str], stdin_data: Option<&[u8]>) -> (i32, Vec<u8>, Vec<u8>) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_diff-lines"));
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd.spawn().unwrap();
    if let Some(data) = stdin_data {
        // The child may exit on a usage error without reading stdin;
        // a broken pipe there is the expected outcome, not a failure.
        let _ = child.stdin.take().unwrap().write_all(data);
    }
    let output = child.wait_with_output().unwrap();
    (output.status.code().unwrap(), output.stdout, output.stderr)
}

#[test]
fn cli_identical_exit_0_no_output() {
    let a = temp_file("same-a", b"one\ntwo\n");
    let b = temp_file("same-b", b"one\ntwo\n");
    let (code, stdout, _) = run_cli(&[a.to_str().unwrap(), b.to_str().unwrap()], None);
    assert_eq!(code, 0);
    assert!(stdout.is_empty());
}

#[test]
fn cli_different_exit_1_with_unified_output() {
    let a = temp_file("diff-a", b"one\ntwo\nthree\n");
    let b = temp_file("diff-b", b"one\nTWO\nthree\n");
    let (code, stdout, _) = run_cli(&[a.to_str().unwrap(), b.to_str().unwrap()], None);
    assert_eq!(code, 1);
    let text = String::from_utf8(stdout).unwrap();
    assert!(text.contains("-two\n+TWO\n"), "{text}");
    assert!(text.starts_with("--- "), "{text}");
}

#[test]
fn cli_missing_file_exit_2() {
    let a = temp_file("present", b"x\n");
    let (code, stdout, stderr) = run_cli(
        &[a.to_str().unwrap(), "/nonexistent/diff-lines-nope"],
        None,
    );
    assert_eq!(code, 2);
    assert!(stdout.is_empty());
    assert!(!stderr.is_empty());
}

#[test]
fn cli_usage_errors_exit_2() {
    assert_eq!(run_cli(&[], None).0, 2);
    assert_eq!(run_cli(&["only-one"], None).0, 2);
    assert_eq!(run_cli(&["a", "b", "c"], None).0, 2);
    assert_eq!(run_cli(&["--bogus", "a", "b"], None).0, 2);
    assert_eq!(run_cli(&["-U", "banana", "a", "b"], None).0, 2);
    assert_eq!(run_cli(&["-", "-"], Some(b"x\n")).0, 2);
    assert_eq!(run_cli(&["--help"], None).0, 0);
}

#[test]
fn cli_context_flag_forms() {
    let a = temp_file("ctx-a", b"1\n2\n3\n4\n5\n");
    let b = temp_file("ctx-b", b"1\n2\nX\n4\n5\n");
    for flag in [&["-U", "0"][..], &["-U0"][..], &["--context", "0"][..], &["--context=0"][..]] {
        let mut args: Vec<&str> = flag.to_vec();
        args.push(a.to_str().unwrap());
        args.push(b.to_str().unwrap());
        let (code, stdout, _) = run_cli(&args, None);
        assert_eq!(code, 1);
        let text = String::from_utf8(stdout).unwrap();
        assert_eq!(text.matches("@@").count(), 2);
        assert!(!text.contains(" 2\n"));
    }
    // -u accepted and changes nothing.
    let (code, _, _) = run_cli(&["-u", a.to_str().unwrap(), b.to_str().unwrap()], None);
    assert_eq!(code, 1);
}

#[test]
fn cli_labels() {
    let a = temp_file("label-a", b"x\n");
    let b = temp_file("label-b", b"y\n");
    let (code, stdout, _) = run_cli(
        &[
            "--label",
            "old.txt",
            "--label",
            "new.txt",
            a.to_str().unwrap(),
            b.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(code, 1);
    assert!(String::from_utf8(stdout)
        .unwrap()
        .starts_with("--- old.txt\n+++ new.txt\n"));
}

#[test]
fn cli_stdin_as_one_side() {
    let b = temp_file("stdin-b", b"one\nTWO\n");
    let (code, stdout, _) = run_cli(&["-", b.to_str().unwrap()], Some(b"one\ntwo\n"));
    assert_eq!(code, 1);
    assert!(String::from_utf8(stdout).unwrap().contains("-two\n+TWO\n"));
    let (code, stdout, _) = run_cli(&["-", b.to_str().unwrap()], Some(b"one\nTWO\n"));
    assert_eq!(code, 0);
    assert!(stdout.is_empty());
}

#[test]
fn cli_binary_files_reported_not_diffed() {
    let a = temp_file("bin-a", b"a\0b\n");
    let b = temp_file("bin-b", b"a\0c\n");
    let (code, stdout, _) = run_cli(&[a.to_str().unwrap(), b.to_str().unwrap()], None);
    assert_eq!(code, 1);
    let text = String::from_utf8(stdout).unwrap();
    assert!(text.starts_with("Binary files "), "{text}");
    assert!(text.trim_end().ends_with("differ"), "{text}");
    // Identical binary files: exit 0, silent.
    let (code, stdout, _) = run_cli(&[a.to_str().unwrap(), a.to_str().unwrap()], None);
    assert_eq!(code, 0);
    assert!(stdout.is_empty());
    // --text forces a line diff anyway.
    let (code, stdout, _) = run_cli(&["--text", a.to_str().unwrap(), b.to_str().unwrap()], None);
    assert_eq!(code, 1);
    assert!(stdout.starts_with(b"--- "));
}

#[test]
fn cli_no_newline_marker() {
    let a = temp_file("nonl-a", b"one\ntwo");
    let b = temp_file("nonl-b", b"one\ntwo\n");
    let (code, stdout, _) = run_cli(&[a.to_str().unwrap(), b.to_str().unwrap()], None);
    assert_eq!(code, 1);
    assert!(String::from_utf8(stdout)
        .unwrap()
        .contains("\\ No newline at end of file\n"));
}
