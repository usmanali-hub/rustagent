//! Benchmark: train on the bundled corpus, then measure encode
//! throughput and compression against the naive byte-level baseline
//! (one token per byte) and a word count.
//!
//! Run: cargo run --release --bin bench -- [corpus_path] [vocab_size]

use bpe_tokenizer::BpeTokenizer;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let corpus_path = args
        .first()
        .cloned()
        .unwrap_or_else(|| "data/corpus.txt".to_string());
    let vocab_size: usize = args
        .get(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1024);

    let corpus = std::fs::read_to_string(&corpus_path)
        .unwrap_or_else(|e| panic!("cannot read corpus {corpus_path}: {e}"));
    let bytes = corpus.len();
    let chars = corpus.chars().count();
    let words = corpus.split_whitespace().count();
    println!("corpus: {corpus_path} ({bytes} bytes, {chars} chars, {words} words)");

    let started = Instant::now();
    let tokenizer = BpeTokenizer::train(&corpus, vocab_size).expect("train");
    let train_secs = started.elapsed().as_secs_f64();
    println!(
        "train: vocab {} ({} merges) in {:.3} s",
        tokenizer.vocab_size(),
        tokenizer.merges().len(),
        train_secs
    );

    // Encode throughput: repeat until at least ~2 seconds of work.
    let mut total_tokens: u64 = 0;
    let mut total_bytes: u64 = 0;
    let started = Instant::now();
    let mut rounds = 0u64;
    while started.elapsed().as_secs_f64() < 2.0 {
        let ids = tokenizer.encode(&corpus);
        total_tokens += ids.len() as u64;
        total_bytes += bytes as u64;
        rounds += 1;
    }
    let secs = started.elapsed().as_secs_f64();
    let ids = tokenizer.encode(&corpus);
    println!(
        "encode: {} tokens for the corpus ({rounds} rounds in {secs:.2} s)",
        ids.len()
    );
    println!(
        "encode throughput: {:.0} tokens/sec, {:.2} MB/sec",
        total_tokens as f64 / secs,
        total_bytes as f64 / secs / 1_000_000.0
    );

    // Decode throughput.
    let mut decoded_bytes: u64 = 0;
    let started = Instant::now();
    let mut rounds = 0u64;
    while started.elapsed().as_secs_f64() < 1.0 {
        let text = tokenizer.decode(&ids).expect("decode");
        decoded_bytes += text.len() as u64;
        rounds += 1;
    }
    let secs = started.elapsed().as_secs_f64();
    println!(
        "decode throughput: {:.2} MB/sec ({rounds} rounds)",
        decoded_bytes as f64 / secs / 1_000_000.0
    );

    // Compression against baselines on the same corpus.
    let byte_baseline = bytes; // one token per byte
    println!("\ncompression on the training corpus:");
    println!("  byte baseline (1 token/byte): {byte_baseline} tokens");
    println!("  char count:                   {chars}");
    println!("  word count:                   {words}");
    println!("  bpe tokens:                   {}", ids.len());
    println!(
        "  bpe vs byte baseline:         {:.2}x fewer tokens ({:.2} bytes/token)",
        byte_baseline as f64 / ids.len() as f64,
        bytes as f64 / ids.len() as f64
    );
    println!(
        "  bpe vs words:                 {:.2} tokens/word",
        ids.len() as f64 / words as f64
    );

    // Roundtrip check, so the bench never reports numbers for a broken codec.
    let roundtrip = tokenizer.decode(&ids).expect("decode");
    assert_eq!(roundtrip, corpus, "roundtrip must be exact");
    println!("\nroundtrip: exact ({} bytes)", roundtrip.len());
}
