use text_chunker::{chunk_text, format_jsonl, Chunk, Config, Strategy};

fn cfg(strategy: Strategy, chunk_size: usize, overlap: usize) -> Config {
    Config {
        strategy,
        chunk_size,
        overlap,
    }
}

fn texts(chunks: &[Chunk]) -> Vec<&str> {
    chunks.iter().map(|c| c.text.as_str()).collect()
}

fn spans(chunks: &[Chunk]) -> Vec<(usize, usize)> {
    chunks.iter().map(|c| (c.start_char, c.end_char)).collect()
}

#[test]
fn fixed_windows_exact_with_overlap() {
    let chunks = chunk_text("abcdefghijklmnopqrst", &cfg(Strategy::Fixed, 10, 3)).unwrap();
    assert_eq!(spans(&chunks), vec![(0, 10), (7, 17), (14, 20)]);
    // Consecutive overlap is exactly the requested 3 chars.
    for pair in chunks.windows(2) {
        assert_eq!(pair[0].end_char - pair[1].start_char, 3);
    }
}

#[test]
fn fixed_exact_multiple_has_no_trailing_empty_chunk() {
    let chunks = chunk_text("abcdefghijklmnopqrst", &cfg(Strategy::Fixed, 10, 0)).unwrap();
    assert_eq!(spans(&chunks), vec![(0, 10), (10, 20)]);
}

#[test]
fn fixed_covers_leading_and_trailing_whitespace() {
    let source = "  abcdefghij  ";
    let chunks = chunk_text(source, &cfg(Strategy::Fixed, 5, 0)).unwrap();
    let joined: String = chunks.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(joined, source);
}

#[test]
fn sentence_packing_respects_size_and_boundaries() {
    let source = "One two three. Four five six. Seven eight nine.";
    let chunks = chunk_text(source, &cfg(Strategy::Sentence, 30, 0)).unwrap();
    assert_eq!(
        texts(&chunks),
        vec!["One two three. Four five six.", "Seven eight nine."]
    );
    assert!(chunks.iter().all(|c| c.char_len() <= 30));
}

#[test]
fn sentence_overlap_carries_trailing_sentence() {
    let source = "One two three. Four five six. Seven eight nine.";
    let chunks = chunk_text(source, &cfg(Strategy::Sentence, 45, 14)).unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0].text, "One two three. Four five six.");
    // Second chunk re-includes the trailing 14-char sentence.
    assert_eq!(chunks[1].text, "Four five six. Seven eight nine.");
    assert_eq!(chunks[0].end_char - chunks[1].start_char, 14);
}

#[test]
fn sentence_overlap_below_unit_size_carries_nothing() {
    // Trailing sentence is 14 chars; overlap 5 cannot carry part of a
    // sentence, so chunks do not overlap at all (documented granularity).
    let source = "One two three. Four five six. Seven eight nine.";
    let chunks = chunk_text(source, &cfg(Strategy::Sentence, 30, 5)).unwrap();
    assert_eq!(chunks.len(), 2);
    assert!(chunks[1].start_char >= chunks[0].end_char);
}

#[test]
fn zero_overlap_never_repeats_text() {
    let source = "Alpha beta gamma. Delta epsilon zeta. Eta theta iota. Kappa lambda mu.";
    let chunks = chunk_text(source, &cfg(Strategy::Sentence, 40, 0)).unwrap();
    for pair in chunks.windows(2) {
        assert!(pair[1].start_char >= pair[0].end_char);
    }
}

#[test]
fn long_sentence_hard_split_with_overlap() {
    let source = format!("{}.", "a".repeat(99));
    let chunks = chunk_text(&source, &cfg(Strategy::Sentence, 30, 10)).unwrap();
    assert_eq!(
        spans(&chunks),
        vec![(0, 30), (20, 50), (40, 70), (60, 90), (80, 100)]
    );
}

#[test]
fn chunk_size_smaller_than_one_word() {
    let chunks = chunk_text("abcdefghij klmnop.", &cfg(Strategy::Sentence, 4, 1)).unwrap();
    assert!(chunks.iter().all(|c| c.char_len() <= 4));
    assert_eq!(chunks[0].start_char, 0);
    assert_eq!(chunks.last().unwrap().end_char, 18);
}

#[test]
fn paragraph_packing_and_blank_lines() {
    let source = "Alpha beta.\n\nGamma delta.\n\nEpsilon zeta eta theta.";
    let chunks = chunk_text(source, &cfg(Strategy::Paragraph, 26, 0)).unwrap();
    assert_eq!(
        texts(&chunks),
        vec!["Alpha beta.\n\nGamma delta.", "Epsilon zeta eta theta."]
    );
}

#[test]
fn oversized_paragraph_falls_back_to_sentences_not_hard_cuts() {
    let source = "First sentence is here. Second sentence follows. Third one ends it.";
    let chunks = chunk_text(source, &cfg(Strategy::Paragraph, 50, 0)).unwrap();
    assert!(chunks.len() >= 2);
    // Every chunk ends at a sentence boundary, never mid-word.
    assert!(chunks.iter().all(|c| c.text.ends_with('.')));
    assert!(chunks.iter().all(|c| c.char_len() <= 50));
}

#[test]
fn abbreviations_decimals_and_initials_do_not_split() {
    let source = "Dr. Smith met Prof. Lee at 3.30 pm. They talked e.g. about models. It worked.";
    let chunks = chunk_text(source, &cfg(Strategy::Sentence, 40, 0)).unwrap();
    assert_eq!(
        texts(&chunks),
        vec![
            "Dr. Smith met Prof. Lee at 3.30 pm.",
            "They talked e.g. about models.",
            "It worked."
        ]
    );
}

#[test]
fn ellipsis_quotes_and_question_marks_end_sentences() {
    let source = "Wait... She said \"Stop now!\" Then left? Yes.";
    let chunks = chunk_text(source, &cfg(Strategy::Sentence, 22, 0)).unwrap();
    assert_eq!(
        texts(&chunks),
        vec!["Wait...", "She said \"Stop now!\"", "Then left? Yes."]
    );
}

#[test]
fn heading_without_punctuation_is_its_own_unit() {
    let source = "Introduction\n\nBody text starts here. More body follows.";
    let chunks = chunk_text(source, &cfg(Strategy::Sentence, 30, 0)).unwrap();
    assert_eq!(chunks[0].text, "Introduction");
}

#[test]
fn unicode_offsets_are_char_offsets() {
    // Urdu words and emoji: char offsets count each emoji as one char,
    // so end_char is well below the byte length.
    let source = "سلام 😀 دنیا. دوسرا جملہ یہاں. تیسرا 🚀 جملہ.";
    let chars: Vec<char> = source.chars().collect();
    let chunks = chunk_text(source, &cfg(Strategy::Sentence, 16, 0)).unwrap();
    assert!(chunks.len() >= 2);
    for chunk in &chunks {
        let slice: String = chars[chunk.start_char..chunk.end_char].iter().collect();
        assert_eq!(slice, chunk.text);
        assert_eq!(chunk.char_len(), chunk.text.chars().count());
    }
    assert!(source.len() > chars.len());
    assert_eq!(chunks.last().unwrap().end_char, chars.len());
}

#[test]
fn empty_and_whitespace_documents_yield_no_chunks() {
    for strategy in [Strategy::Fixed, Strategy::Sentence, Strategy::Paragraph] {
        assert!(chunk_text("", &cfg(strategy, 100, 10)).unwrap().is_empty());
        assert!(chunk_text("  \n\n\t \r\n ", &cfg(strategy, 100, 10))
            .unwrap()
            .is_empty());
    }
}

#[test]
fn single_word_and_unpunctuated_text() {
    let chunks = chunk_text("hello", &cfg(Strategy::Sentence, 100, 10)).unwrap();
    assert_eq!(texts(&chunks), vec!["hello"]);
    let chunks = chunk_text(
        "no punctuation at all in this line",
        &cfg(Strategy::Paragraph, 100, 10),
    )
    .unwrap();
    assert_eq!(chunks.len(), 1);
}

#[test]
fn crlf_paragraphs_and_sentences() {
    let source = "First para here.\r\n\r\nSecond para here.";
    let chunks = chunk_text(source, &cfg(Strategy::Sentence, 20, 0)).unwrap();
    assert_eq!(texts(&chunks), vec!["First para here.", "Second para here."]);
    let chunks = chunk_text(source, &cfg(Strategy::Paragraph, 100, 10)).unwrap();
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].text, source);
}

#[test]
fn approx_tokens_is_ceil_chars_over_four() {
    let chunks = chunk_text("12345678", &cfg(Strategy::Fixed, 100, 0)).unwrap();
    assert_eq!(chunks[0].approx_tokens(), 2);
    let chunks = chunk_text("123456789", &cfg(Strategy::Fixed, 100, 0)).unwrap();
    assert_eq!(chunks[0].approx_tokens(), 3);
}

#[test]
fn invalid_config_is_rejected() {
    assert!(chunk_text("hello world", &cfg(Strategy::Fixed, 0, 0)).is_err());
    assert!(chunk_text("hello world", &cfg(Strategy::Fixed, 10, 10)).is_err());
    assert!(chunk_text("hello world", &cfg(Strategy::Sentence, 10, 11)).is_err());
}

#[test]
fn jsonl_escaping_and_fields() {
    let source = "Quote \" and back\\slash.\nTab\there and \u{1} control. سلام.";
    let chunks = chunk_text(source, &cfg(Strategy::Fixed, 1000, 0)).unwrap();
    let line = format_jsonl("doc\"1", Strategy::Fixed, &chunks[0]);
    assert!(line.contains("\"doc_id\": \"doc\\\"1\""), "{line}");
    assert!(line.contains("\\\" and back\\\\slash.\\nTab\\there"), "{line}");
    assert!(line.contains("\\u0001"), "{line}");
    assert!(line.contains("سلام"), "non-ASCII stays UTF-8: {line}");
    assert!(line.contains("\"chunk_index\": 0"));
    assert!(line.contains("\"strategy\": \"fixed\""));
    assert!(!line.contains('\n'));
}

/// Deterministic pseudo-random document: paragraphs of sentences, some
/// unicode words, one over-long sentence, headings without punctuation.
fn generated_document() -> String {
    let words = [
        "retrieval", "embedding", "vector", "index", "query", "document", "chunk", "overlap",
        "سلام", "دنیا", "model", "token", "🚀", "search", "ranking", "corpus",
    ];
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut doc = String::new();
    for p in 0..40 {
        if p % 9 == 0 {
            doc.push_str(&format!("Section {} overview\n\n", p / 9));
        }
        for _ in 0..(2 + next() % 5) {
            let n = 4 + next() % 14;
            for w in 0..n {
                if w > 0 {
                    doc.push(' ');
                }
                doc.push_str(words[(next() % words.len() as u64) as usize]);
            }
            doc.push_str(match next() % 4 {
                0 => "? ",
                1 => "! ",
                _ => ". ",
            });
        }
        doc.push_str("\n\n");
        if p == 17 {
            // One sentence far longer than any test chunk size.
            doc.push_str(&"filler ".repeat(90));
            doc.push_str("end.\n\n");
        }
    }
    doc
}

#[test]
fn offset_reconstruction_property_all_strategies() {
    let source = generated_document();
    let chars: Vec<char> = source.chars().collect();
    for strategy in [Strategy::Fixed, Strategy::Sentence, Strategy::Paragraph] {
        for (size, overlap) in [(200, 40), (97, 0), (64, 63), (1000, 100)] {
            let chunks = chunk_text(&source, &cfg(strategy, size, overlap)).unwrap();
            assert!(!chunks.is_empty(), "{strategy:?} {size}/{overlap}");
            let mut covered = vec![false; chars.len()];
            let mut prev_start: Option<usize> = None;
            let mut prev_end = 0;
            for (i, chunk) in chunks.iter().enumerate() {
                assert_eq!(chunk.index, i);
                assert!(chunk.char_len() <= size, "{strategy:?} chunk over size");
                assert!(chunk.char_len() > 0);
                // Exact reconstruction from offsets.
                let slice: String = chars[chunk.start_char..chunk.end_char].iter().collect();
                assert_eq!(slice, chunk.text, "{strategy:?} {size}/{overlap} chunk {i}");
                // Starts strictly increase; ends strictly increase, so
                // every chunk contains new material (no duplicate-only
                // chunk, no infinite carry loop).
                if let Some(ps) = prev_start {
                    assert!(chunk.start_char > ps);
                }
                assert!(chunk.end_char > prev_end);
                prev_start = Some(chunk.start_char);
                prev_end = chunk.end_char;
                for flag in &mut covered[chunk.start_char..chunk.end_char] {
                    *flag = true;
                }
            }
            // Every non-whitespace char is covered by some chunk.
            for (i, c) in chars.iter().enumerate() {
                if !c.is_whitespace() {
                    assert!(covered[i], "{strategy:?} {size}/{overlap}: char {i} uncovered");
                }
            }
        }
    }
}
