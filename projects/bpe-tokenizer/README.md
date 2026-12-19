# bpe-tokenizer

A byte-level BPE (Byte Pair Encoding) tokenizer in pure std Rust — no external crates. Train merges from a corpus, encode and decode with an exact roundtrip, save and load the model as plain text.

Byte-level means the base vocabulary is the 256 possible bytes. Every input encodes; there are no unknown tokens. Text in scripts the training corpus never saw falls back to byte tokens and still roundtrips exactly.

## How it works

- Text is split into segments: runs of non-whitespace bytes, plus single whitespace bytes. Merges never cross a whitespace boundary, so word structure is preserved and decode is exact.
- Training counts adjacent pairs inside words (weighted by word frequency), merges the most frequent pair, and repeats until the target vocabulary size is reached or no pair occurs at least twice. Ties break toward the lexicographically smallest pair, so training is deterministic.
- Encoding applies merges in rank order: repeatedly merge the lowest-rank adjacent pair until none apply.
- The model file is plain text: a `BPE1` header, then one `merge a b` line per merge in rank order. Token ids 0–255 are single bytes; each merge creates the next id.

## Quickstart

```bash
cargo build --release

# train on the bundled corpus
./target/release/bpe-tokenizer train data/corpus.txt 1024 model.bpe

# encode / decode
./target/release/bpe-tokenizer encode model.bpe "the tokenizer merges frequent pairs"
./target/release/bpe-tokenizer decode model.bpe 258 32 603 32 553 32 102 295 372 594 32 508 115

# compression stats for a file
./target/release/bpe-tokenizer stats model.bpe data/corpus.txt

# benchmark
cargo run --release --bin bench
```

Actual output:

```
trained on 36026 bytes (36026 chars): 390 merges, vocab 646, in 8.6 ms -> model.bpe
258 32 603 32 553 32 102 295 372 594 32 508 115
the tokenizer merges frequent pairs
```

Training asked for vocab 1024 but stopped at 646: after 390 merges no adjacent pair in this corpus occurs twice, and the trainer stops rather than learning one-off merges. That is the stated stopping rule, not a bug.

## Benchmark

Corpus: `data/corpus.txt`, 36,026 bytes of templated English prose (5,637 words), bundled in this repo. Release build, `cargo run --release --bin bench`:

```
corpus: data/corpus.txt (36026 bytes, 36026 chars, 5637 words)
train: vocab 646 (390 merges) in 0.008 s
encode: 11334 tokens for the corpus (619 rounds in 2.00 s)
encode throughput: 3505300 tokens/sec, 11.14 MB/sec
decode throughput: 424.49 MB/sec (11783 rounds)

compression on the training corpus:
  byte baseline (1 token/byte): 36026 tokens
  char count:                   36026
  word count:                   5637
  bpe tokens:                   11334
  bpe vs byte baseline:         3.18x fewer tokens (3.18 bytes/token)
  bpe vs words:                 2.01 tokens/word

roundtrip: exact (36026 bytes)
```

Baselines, stated plainly:

- **Byte baseline** (one token per byte, the naive floor): 36,026 tokens. BPE uses 3.18× fewer.
- **Word baseline**: 5,637 words. BPE averages 2.01 tokens per word on this corpus.
- **Held-out check**: on a sentence built from words outside the corpus ("quantum bicycles negotiate with sleepy volcanoes while juggling watermelons"), compression drops to 1.46 bytes/token and 5.78 tokens/word. The 3.18 figure is in-sample; expect less on new text, and much less on text unlike the training corpus. That gap is the honest cost of a small, narrow corpus.

Encode throughput (11.14 MB/sec) is the weak number here: the encoder rescans each word for the lowest-rank pair after every merge, which is simple and correct but quadratic-ish on long words. Decode is a table lookup and runs at 424 MB/sec. A production tokenizer would cache word encodings; this one does not, and the benchmark says so.

## Tests

`cargo test` — 9 tests, all passing:

- first merges on the known tiny corpus `aaabdaaabac` are `(a, a)` then `(a, b)`, by pair counts and the tie rule
- exact roundtrip on empty input, whitespace mixes, accented text, and emoji
- unseen scripts (Chinese, Arabic) fall back to byte tokens and roundtrip exactly
- byte-level baseline is one token per byte
- save/load preserves merges and encodings; corrupt models are rejected with clear errors
- training is deterministic and stops when no pair repeats
- compression beats half the byte count on repetitive text

## Design decisions

- **Byte-level base vocabulary.** No unknown tokens, ever; any UTF-8 input roundtrips. The cost: unseen scripts cost one token per byte (3 bytes per Chinese character), so compression there is poor until the corpus covers them.
- **No merges across whitespace.** Simpler than GPT-2-style pre-tokenization regexes, keeps words intact, and makes the roundtrip argument trivial. The cost: common cross-word patterns ("of the") never merge.
- **Deterministic tie-breaking.** Same corpus, same merges, every run — tests can pin exact merge sequences.
- **Plain-text model format.** Diffable, inspectable, no serialization dependency. The cost: larger and slower to parse than a binary format, irrelevant at this scale.
- **Stop at pair count < 2.** Merges that occur once memorize noise; stopping keeps the vocabulary honest about what the corpus supports.

## Failure modes and limits

- Training cost grows with vocabulary size and corpus size: each merge round recounts all pairs, so training is O(merges × corpus tokens). Fine at 36 KB (8 ms); a 100 MB corpus would need an incremental pair-count implementation.
- Encode is O(word length × merges applied) per word with no word cache. Long unbroken tokens (URLs, base64) are the slow path.
- Compression quality is bounded by the corpus. A 36 KB templated corpus yields a 646-token vocabulary; real tokenizers train on gigabytes for 50k+ vocabularies. Numbers here describe this corpus, not BPE in general.
- Decode of arbitrary token ids that splice bytes into invalid UTF-8 yields replacement characters (lossy). Ids produced by `encode` always decode exactly.
- ASCII whitespace defines segment boundaries. Unicode whitespace (e.g. U+00A0) is treated as ordinary bytes: it encodes and roundtrips, but merges may form inside it.

## License

MIT
