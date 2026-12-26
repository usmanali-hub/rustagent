use wordfreq::{count_reader, Counter, Options, STOPWORDS};

fn count(input: &[u8], opts: Options) -> Counter {
    count_reader(input, opts).unwrap()
}

fn top_strings(c: &Counter, n: usize) -> Vec<(String, u64)> {
    c.top(n)
        .into_iter()
        .map(|(w, n)| (String::from_utf8(w.to_vec()).unwrap(), n))
        .collect()
}

#[test]
fn basic_counts_sorted_desc() {
    let c = count(b"the cat sat the cat ran the", Options::default());
    assert_eq!(
        top_strings(&c, 0),
        vec![("the".into(), 3), ("cat".into(), 2), ("ran".into(), 1), ("sat".into(), 1)]
    );
}

#[test]
fn case_folds_ascii() {
    let c = count(b"Hello HELLO hElLo world WORLD", Options::default());
    assert_eq!(top_strings(&c, 0), vec![("hello".into(), 3), ("world".into(), 2)]);
}

#[test]
fn punctuation_and_whitespace_separate() {
    let c = count(b"one,two;three.four\nfive\tsix  (seven)", Options::default());
    assert_eq!(c.stats().tokens_seen, 7);
    assert_eq!(c.stats().unique, 7);
}

#[test]
fn apostrophe_splits_contractions() {
    // Documented limit: no contraction handling.
    let c = count(b"don't can't", Options::default());
    assert_eq!(
        top_strings(&c, 0),
        vec![("t".into(), 2), ("can".into(), 1), ("don".into(), 1)]
    );
}

#[test]
fn digits_are_tokens_and_join_letters() {
    let c = count(b"abc123 abc123 42 42 42 x9", Options::default());
    assert_eq!(
        top_strings(&c, 0),
        vec![("42".into(), 3), ("abc123".into(), 2), ("x9".into(), 1)]
    );
}

#[test]
fn non_ascii_bytes_separate() {
    // "café" in UTF-8: the é bytes are separators, leaving "caf".
    let c = count("café café naïve".as_bytes(), Options::default());
    assert_eq!(top_strings(&c, 0), vec![("caf".into(), 2), ("na".into(), 1), ("ve".into(), 1)]);
}

#[test]
fn empty_input() {
    let c = count(b"", Options::default());
    assert_eq!(top_strings(&c, 0), vec![]);
    assert_eq!(c.stats().tokens_seen, 0);
    assert_eq!(c.stats().bytes_in, 0);
}

#[test]
fn only_separators() {
    let c = count(b"  .,;:!? \n\t---", Options::default());
    assert_eq!(c.stats().tokens_seen, 0);
    assert_eq!(top_strings(&c, 20), vec![]);
}

#[test]
fn trailing_token_without_separator_counts() {
    let c = count(b"alpha beta alpha", Options::default());
    assert_eq!(top_strings(&c, 0), vec![("alpha".into(), 2), ("beta".into(), 1)]);
}

#[test]
fn token_split_across_chunks_counts_once_whole() {
    let mut c = Counter::new(Options::default());
    c.feed(b"hel");
    c.feed(b"lo wor");
    c.feed(b"ld hello");
    c.finish();
    assert_eq!(top_strings(&c, 0), vec![("hello".into(), 2), ("world".into(), 1)]);
    assert_eq!(c.stats().tokens_seen, 3);
}

#[test]
fn byte_at_a_time_feeding_matches_whole() {
    let input = b"The quick brown fox jumps over the lazy dog. The dog barks!";
    let whole = count(input, Options::default());
    let mut drip = Counter::new(Options::default());
    for b in input {
        drip.feed(&[*b]);
    }
    drip.finish();
    assert_eq!(top_strings(&drip, 0), top_strings(&whole, 0));
    assert_eq!(drip.stats(), whole.stats());
}

#[test]
fn top_n_truncates_and_zero_means_all() {
    let c = count(b"a a a b b c d", Options::default());
    assert_eq!(top_strings(&c, 2), vec![("a".into(), 3), ("b".into(), 2)]);
    assert_eq!(top_strings(&c, 0).len(), 4);
    assert_eq!(top_strings(&c, 100).len(), 4);
}

#[test]
fn ties_break_by_word_ascending() {
    let c = count(b"zebra mango apple mango zebra apple kiwi", Options::default());
    assert_eq!(
        top_strings(&c, 0),
        vec![
            ("apple".into(), 2),
            ("mango".into(), 2),
            ("zebra".into(), 2),
            ("kiwi".into(), 1)
        ]
    );
}

#[test]
fn min_len_filters_short_tokens() {
    let opts = Options { min_len: 3, stopwords: false };
    let c = count(b"a bb ccc dddd bb ccc", opts);
    assert_eq!(top_strings(&c, 0), vec![("ccc".into(), 2), ("dddd".into(), 1)]);
    // Seen counts everything; counted counts what survived the filter.
    assert_eq!(c.stats().tokens_seen, 6);
    assert_eq!(c.stats().tokens_counted, 3);
}

#[test]
fn stopwords_dropped_only_when_enabled() {
    let input = b"the cat and the dog";
    let kept = count(input, Options::default());
    assert_eq!(kept.stats().unique, 4);
    let opts = Options { min_len: 1, stopwords: true };
    let dropped = count(input, opts);
    assert_eq!(top_strings(&dropped, 0), vec![("cat".into(), 1), ("dog".into(), 1)]);
    assert_eq!(dropped.stats().tokens_seen, 5);
    assert_eq!(dropped.stats().tokens_counted, 2);
}

#[test]
fn stopwords_match_after_case_folding() {
    let opts = Options { min_len: 1, stopwords: true };
    let c = count(b"The THE tHe cat", opts);
    assert_eq!(top_strings(&c, 0), vec![("cat".into(), 1)]);
}

#[test]
fn stopword_list_is_sorted_for_binary_search() {
    let mut sorted = STOPWORDS.to_vec();
    sorted.sort_unstable();
    assert_eq!(sorted, STOPWORDS);
    assert!(STOPWORDS.contains(&"the"));
}

#[test]
fn min_len_and_stopwords_combine() {
    let opts = Options { min_len: 4, stopwords: true };
    // "with" is a stopword of length 4; "cat" is short; only "dogs" survives.
    let c = count(b"with cat dogs dogs", opts);
    assert_eq!(top_strings(&c, 0), vec![("dogs".into(), 2)]);
}

#[test]
fn stats_are_exact() {
    let input = b"One two TWO three three three";
    let c = count(input, Options::default());
    let s = c.stats();
    assert_eq!(s.bytes_in, input.len() as u64);
    assert_eq!(s.tokens_seen, 6);
    assert_eq!(s.tokens_counted, 6);
    assert_eq!(s.unique, 3);
}

#[test]
fn very_long_token() {
    let long = vec![b'x'; 1_000_000];
    let mut input = long.clone();
    input.extend_from_slice(b" ");
    input.extend_from_slice(&long);
    let c = count(&input, Options::default());
    let top = c.top(0);
    assert_eq!(top.len(), 1);
    assert_eq!(top[0].1, 2);
    assert_eq!(top[0].0.len(), 1_000_000);
}

#[test]
fn nul_and_invalid_utf8_are_separators() {
    let c = count(b"ab\x00cd\xff\xfeab", Options::default());
    assert_eq!(top_strings(&c, 0), vec![("ab".into(), 2), ("cd".into(), 1)]);
}

#[test]
fn crlf_and_mixed_line_endings() {
    let c = count(b"one\r\ntwo\rone\ntwo", Options::default());
    assert_eq!(top_strings(&c, 0), vec![("one".into(), 2), ("two".into(), 2)]);
}
