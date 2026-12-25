use std::io::Cursor;

use dedup_lines::{dedup, Options, Stats};

fn run(input: &[u8], opts: Options) -> (Vec<u8>, Stats) {
    let mut out: Vec<u8> = Vec::new();
    let stats = dedup(Cursor::new(input.to_vec()), &mut out, &opts).unwrap();
    (out, stats)
}

fn plain() -> Options {
    Options::default()
}

#[test]
fn basic_dedup_preserves_first_occurrence_order() {
    let (out, stats) = run(b"b\na\nb\nc\na\nb\n", plain());
    assert_eq!(out, b"b\na\nc\n");
    assert_eq!(stats.lines_in, 6);
    assert_eq!(stats.unique, 3);
    assert_eq!(stats.duplicates_removed, 3);
}

#[test]
fn all_unique_passes_through_unchanged() {
    let input = b"one\ntwo\nthree\n";
    let (out, stats) = run(input, plain());
    assert_eq!(out, input);
    assert_eq!(stats.duplicates_removed, 0);
}

#[test]
fn all_same_line_collapses_to_one() {
    let (out, stats) = run(b"x\nx\nx\nx\n", plain());
    assert_eq!(out, b"x\n");
    assert_eq!(stats.unique, 1);
    assert_eq!(stats.duplicates_removed, 3);
}

#[test]
fn empty_input_is_zero_lines() {
    let (out, stats) = run(b"", plain());
    assert_eq!(out, b"");
    assert_eq!(stats, Stats::default());
}

#[test]
fn empty_lines_deduplicate_like_any_line() {
    let (out, stats) = run(b"\n\na\n\n", plain());
    assert_eq!(out, b"\na\n");
    assert_eq!(stats.lines_in, 4);
    assert_eq!(stats.unique, 2);
}

#[test]
fn final_line_without_newline_counts_and_gets_one() {
    let (out, stats) = run(b"a\nb", plain());
    assert_eq!(out, b"a\nb\n");
    assert_eq!(stats.lines_in, 2);
}

#[test]
fn final_line_without_newline_can_be_a_duplicate() {
    let (out, stats) = run(b"a\nb\na", plain());
    assert_eq!(out, b"a\nb\n");
    assert_eq!(stats.duplicates_removed, 1);
}

#[test]
fn crlf_is_terminator_not_content() {
    let (out, stats) = run(b"a\r\nb\r\na\r\n", plain());
    assert_eq!(out, b"a\nb\n");
    assert_eq!(stats.unique, 2);
}

#[test]
fn crlf_and_lf_spellings_of_same_line_deduplicate() {
    let (out, stats) = run(b"a\r\na\n", plain());
    assert_eq!(out, b"a\n");
    assert_eq!(stats.duplicates_removed, 1);
}

#[test]
fn lone_cr_inside_line_is_content() {
    // Only \r immediately before \n is stripped; a bare \r is data.
    let (out, stats) = run(b"a\rb\na\rb\n", plain());
    assert_eq!(out, b"a\rb\n");
    assert_eq!(stats.unique, 1);
}

#[test]
fn count_mode_prefixes_counts_in_first_occurrence_order() {
    let opts = Options {
        count: true,
        ..plain()
    };
    let (out, stats) = run(b"b\na\nb\nb\na\nc\n", opts);
    assert_eq!(out, b"3\tb\n2\ta\n1\tc\n");
    assert_eq!(stats.unique, 3);
    assert_eq!(stats.bytes_out, out.len() as u64);
}

#[test]
fn count_mode_empty_input_emits_nothing() {
    let opts = Options {
        count: true,
        ..plain()
    };
    let (out, stats) = run(b"", opts);
    assert_eq!(out, b"");
    assert_eq!(stats.unique, 0);
}

#[test]
fn ignore_case_folds_ascii_and_keeps_first_spelling() {
    let opts = Options {
        ignore_case: true,
        ..plain()
    };
    let (out, stats) = run(b"Hello\nHELLO\nhello\nWorld\n", opts);
    assert_eq!(out, b"Hello\nWorld\n");
    assert_eq!(stats.duplicates_removed, 2);
}

#[test]
fn ignore_case_does_not_fold_non_ascii() {
    // Byte tool: 0xC4 0x80 (Ā) vs 0xC4 0x81 (ā) stay distinct.
    let opts = Options {
        ignore_case: true,
        ..plain()
    };
    let (out, stats) = run("\u{100}\n\u{101}\n".as_bytes(), opts);
    assert_eq!(stats.unique, 2);
    assert_eq!(out, "\u{100}\n\u{101}\n".as_bytes());
}

#[test]
fn trim_normalizes_ends_and_internal_runs() {
    let opts = Options {
        trim: true,
        ..plain()
    };
    let (out, stats) = run(b"  a  b \n\ta\tb\t\na b\n", opts);
    // First occurrence emitted verbatim, whitespace and all.
    assert_eq!(out, b"  a  b \n");
    assert_eq!(stats.unique, 1);
}

#[test]
fn trim_makes_whitespace_only_lines_equal_to_empty() {
    let opts = Options {
        trim: true,
        ..plain()
    };
    let (out, stats) = run(b"   \n\n\t\n", opts);
    assert_eq!(out, b"   \n");
    assert_eq!(stats.unique, 1);
}

#[test]
fn without_trim_whitespace_variants_are_distinct() {
    let (_out, stats) = run(b"a b\na  b\n a b\n", plain());
    assert_eq!(stats.unique, 3);
}

#[test]
fn trim_and_ignore_case_combine() {
    let opts = Options {
        trim: true,
        ignore_case: true,
        ..plain()
    };
    let (out, stats) = run(b"  Hello   World \nhello world\nHELLO\tWORLD\n", opts);
    assert_eq!(out, b"  Hello   World \n");
    assert_eq!(stats.duplicates_removed, 2);
}

#[test]
fn count_with_normalization_counts_the_group() {
    let opts = Options {
        count: true,
        ignore_case: true,
        trim: true,
        ..plain()
    };
    let (out, _stats) = run(b" A \na\nb\nA\n", opts);
    assert_eq!(out, b"3\t A \n1\tb\n");
}

#[test]
fn invalid_utf8_passes_through_as_bytes() {
    let input: &[u8] = b"\xff\xfe\nok\n\xff\xfe\n\x80\x81\n";
    let (out, stats) = run(input, plain());
    assert_eq!(out, b"\xff\xfe\nok\n\x80\x81\n");
    assert_eq!(stats.unique, 3);
}

#[test]
fn very_long_lines_deduplicate() {
    let long = vec![b'x'; 1_000_000];
    let mut input = Vec::new();
    input.extend_from_slice(&long);
    input.push(b'\n');
    input.extend_from_slice(b"short\n");
    input.extend_from_slice(&long);
    input.push(b'\n');
    let (out, stats) = run(&input, plain());
    assert_eq!(stats.unique, 2);
    assert_eq!(out.len(), 1_000_000 + 1 + 6);
}

#[test]
fn stats_bytes_in_and_out_are_exact() {
    // "ab\n" (3) + "ab\r\n" (4) + "c" (1) = 8 in; "ab\n" + "c\n" = 5 out.
    let (out, stats) = run(b"ab\nab\r\nc", plain());
    assert_eq!(out, b"ab\nc\n");
    assert_eq!(stats.bytes_in, 8);
    assert_eq!(stats.bytes_out, 5);
    assert_eq!(stats.lines_in, 3);
}

#[test]
fn nul_bytes_are_ordinary_content() {
    let (out, stats) = run(b"a\0b\na\0b\na\0c\n", plain());
    assert_eq!(out, b"a\0b\na\0c\n");
    assert_eq!(stats.unique, 2);
}
