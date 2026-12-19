use bpe_tokenizer::{BpeError, BpeTokenizer};

#[test]
fn first_merge_on_known_tiny_corpus() {
    // Classic BPE example word: "aaabdaaabac".
    // Adjacent pairs: aa x4, ab x2, bd x1, da x1, ba x1, ac x1.
    // The most frequent pair is (a, a) = (97, 97), so it merges first.
    let corpus = "aaabdaaabac ".repeat(4);
    let tok = BpeTokenizer::train(&corpus, 258).unwrap();
    assert_eq!(tok.merges().len(), 2);
    assert_eq!(tok.merges()[0], (97, 97));
    // After merging aa -> 256, the word is [256, a, b, d, 256, a, b, a, c]
    // per repetition; pair (256, a) occurs 8 times, (a, b) 8 times too.
    // Tie breaks to the lexicographically smaller pair: (97, 98).
    assert_eq!(tok.merges()[1], (97, 98));
}

#[test]
fn roundtrip_exact_on_varied_inputs() {
    let tok = BpeTokenizer::train("the quick brown fox jumps over the lazy dog", 300).unwrap();
    for input in [
        "",
        "a",
        "hello world",
        "  leading and trailing  ",
        "tabs\tand\nnewlines\r\nmixed",
        "héllo wörld, naïve café",
        "tokenizers 🚀 handle emoji",
        "the the the the the",
        "zzzzzz unseen letters qqqq",
    ] {
        let ids = tok.encode(input);
        let back = tok.decode(&ids).unwrap();
        assert_eq!(back, input, "roundtrip failed for {input:?}");
    }
}

#[test]
fn unseen_scripts_fall_back_to_bytes_and_roundtrip() {
    // Train on plain English only; Chinese and Arabic input must still
    // encode (byte fallback: no unknown tokens) and roundtrip exactly.
    let tok = BpeTokenizer::train("english text only here", 280).unwrap();
    for input in ["你好世界", "مرحبا بالعالم", "mixed English 和中文 text"] {
        let ids = tok.encode(input);
        assert!(!ids.is_empty());
        assert_eq!(tok.decode(&ids).unwrap(), input);
    }
    // Unseen script bytes stay unmerged: one token per byte.
    let ids = tok.encode("你好");
    assert_eq!(ids.len(), "你好".len());
    assert!(ids.iter().all(|&id| id < 256));
}

#[test]
fn byte_level_baseline_is_one_token_per_byte() {
    let tok = BpeTokenizer::byte_level();
    assert_eq!(tok.vocab_size(), 256);
    let ids = tok.encode("héllo");
    assert_eq!(ids.len(), "héllo".len()); // bytes, not chars
    assert_eq!(tok.decode(&ids).unwrap(), "héllo");
}

#[test]
fn save_load_roundtrip_preserves_encoding() {
    let corpus = "byte pair encoding learns merges from repeated patterns in text";
    let tok = BpeTokenizer::train(corpus, 320).unwrap();
    let path = std::env::temp_dir().join(format!("bpe-test-{}.model", std::process::id()));
    tok.save(&path).unwrap();
    let loaded = BpeTokenizer::load(&path).unwrap();
    assert_eq!(loaded.vocab_size(), tok.vocab_size());
    assert_eq!(loaded.merges(), tok.merges());
    for input in ["byte pair encoding", "unseen words entirely", ""] {
        assert_eq!(loaded.encode(input), tok.encode(input));
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn training_is_deterministic() {
    let corpus = "deterministic training gives the same merges every run, every run";
    let a = BpeTokenizer::train(corpus, 300).unwrap();
    let b = BpeTokenizer::train(corpus, 300).unwrap();
    assert_eq!(a.merges(), b.merges());
}

#[test]
fn compression_beats_byte_baseline_on_repetitive_text() {
    let corpus = "the tokenizer merges the most frequent pairs in the text ".repeat(50);
    let tok = BpeTokenizer::train(&corpus, 512).unwrap();
    let ids = tok.encode(&corpus);
    assert!(
        ids.len() < corpus.len() / 2,
        "expected strong compression, got {} tokens for {} bytes",
        ids.len(),
        corpus.len()
    );
    assert_eq!(tok.decode(&ids).unwrap(), corpus);
}

#[test]
fn training_stops_when_no_pair_repeats() {
    // Every adjacent pair occurs once, so no merge is learned even
    // though the requested vocab is large.
    let tok = BpeTokenizer::train("abcdef ghijkl", 1000).unwrap();
    assert_eq!(tok.merges().len(), 0);
    assert_eq!(tok.vocab_size(), 256);
}

#[test]
fn errors_are_clear() {
    assert!(matches!(
        BpeTokenizer::train("text", 100),
        Err(BpeError::VocabTooSmall(100))
    ));
    let tok = BpeTokenizer::byte_level();
    assert!(matches!(tok.decode(&[9999]), Err(BpeError::BadTokenId(9999))));
    assert!(matches!(
        BpeTokenizer::from_model_str("NOPE\n"),
        Err(BpeError::BadModel(_))
    ));
    // A merge referencing a token that does not exist yet is rejected.
    assert!(matches!(
        BpeTokenizer::from_model_str("BPE1\nmerge 300 97\n"),
        Err(BpeError::BadModel(_))
    ));
}
