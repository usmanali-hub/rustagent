# rustagent

Small, finished Rust projects — tokenizers, parsers, data tools — each with tests and measured numbers.

Each project is self-contained: its own Cargo project, its own README with results and failure modes, and a benchmark with a baseline next to every headline number. Projects use the standard library first; dependencies are added only when they earn their place.

## Projects

| Project | What it is | Headline result |
|---|---|---|
| [bpe-tokenizer](projects/bpe-tokenizer/) | Byte-level BPE tokenizer: train merges, encode/decode with exact roundtrip, plain-text model files | 3.18 bytes/token on its 36 KB corpus (1.46 held-out); 3.5M tokens/sec encode |
| [jsonl-stats](projects/jsonl-stats/) | Streaming JSONL analyzer: per-field stats with exact percentiles, top-10 value counts, equality filters | 593k lines/sec on 200k lines, 5.49× the equivalent Python baseline |
| [csv-profiler](projects/csv-profiler/) | Streaming CSV profiler: per-column types, null rates, numeric stats, exact distinct counts, top-5 values; hand-rolled parser, std only | 329k rows/sec on 200k rows, 7.20× the equivalent Python baseline |
| [log-stats](projects/log-stats/) | Streaming HTTP access-log analyzer: status classes, error rate, bytes total, latency p50/p95/p99 from a bounded 1 ms histogram, exact top paths; hand-rolled parser, std only | 2.28M lines/sec on 200k lines, 8.37× the equivalent Python baseline |
| [text-chunker](projects/text-chunker/) | Document chunker for RAG: fixed, sentence-aware and paragraph-aware strategies, overlapping chunks, exact char offsets, JSONL output; std only | 54.2 MB/sec on a 20 MB corpus, 5.04× the equivalent Python baseline |
| [md-linkcheck](projects/md-linkcheck/) | Markdown link/anchor checker: relative files, GitHub heading slugs, reference links, code-fence aware; std only | 2,001 files / 24,330 links checked, 330 planted broken found exactly, 7.84× the equivalent Python baseline |
| [dedup-lines](projects/dedup-lines/) | Streaming line deduplication preserving first-occurrence order: byte-oriented (invalid UTF-8 passes through), `--count`, ASCII `--ignore-case`, whitespace `--trim`, stats on stderr; std only | 3.47M lines/sec on 500k lines (89.9% duplicates), 7.19× the equivalent Python baseline, byte-identical to awk |
| [wordfreq](projects/wordfreq/) | Streaming word-frequency counter: top-N (count desc, word asc on ties), built-in stopwords, min-length filter, ASCII tokens, chunk-boundary safe; std only | 13.1M tokens/sec on 4M tokens, 4.67× the equivalent Python baseline, 7.4 MB vs 271 MB peak memory |
| [sha256-tool](projects/sha256-tool/) | SHA-256 from scratch (FIPS 180-4): streaming library + sha256sum-compatible CLI, NIST vectors, every padding boundary and split point tested; std only, no unsafe, no intrinsics | 147 MB/sec scalar on 256 MiB; Python hashlib/OpenSSL with SHA-NI is 4.94× faster (724 MB/sec), sha256sum 791 MB/sec — digests byte-identical across all three |
| [json-flatten](projects/json-flatten/) | Flatten nested JSON to dotted-path `key=value` lines: hand-written recursive-descent parser, leaves emitted during parse, no DOM, literal numbers, duplicate keys preserved; std only | 10.3M leaves/sec on 100k nested records (43.9 MB), 21.60× the equivalent Python baseline, 44 MB vs 713 MB peak memory |
| [glob-match](projects/glob-match/) | Glob pattern engine + grep-shaped CLI: `*`, `?`, character classes, `**` path segments, escapes, `--path` mode; DP matcher, no exponential blowup; std only | 7.68M lines/sec on 1M path-like strings across six patterns, 3.10× the equivalent Python fnmatch baseline, 0 disagreements in 948,276 oracle cases vs `fnmatchcase` |
| [diff-lines](projects/diff-lines/) | Line diff tool: Myers exact core, unique-anchor splitting for large files, capped fallback instead of the quadratic worst case, unified output, `diff(1)` exit codes; std only | 1.30M lines/sec on a 50k-line pair with scattered edits, 7.05× the equivalent Python difflib baseline, both outputs verified to reconstruct the target; 557 oracle cases vs `diff -u --minimal`, 0 failures |
| [base64-tool](projects/base64-tool/) | Base64 (RFC 4648) from scratch: streaming encode/decode, standard and URL-safe alphabets, 76-column coreutils-shaped wrapping, strict decode (invalid chars, bad/missing padding, non-canonical trailing bits rejected with input offsets); std only | 843 MB/sec wrapped encode on 64 MiB, 8.19× the Python `encodebytes` baseline (820 MB/sec no-wrap, 3.22× Python's C `b64encode`); decode 545 MB/sec, 2.26× Python `b64decode`; byte-identical to Python oracle and coreutils, 1,004 oracle cases, 0 failures |
| [uuid-tool](projects/uuid-tool/) | UUID (RFC 9562) generation and inspection from scratch: strict canonical parsing (hyphen/hex/version/variant validation with exact error offsets), v4 from buffered `/dev/urandom`, time-ordered v7 with a randomly-seeded monotonic counter (strictly increasing within one generator, waits instead of borrowing future timestamps), v7/v1/v6 timestamp extraction; std only | 6.24M v4 UUIDs/sec generated, 36.0× the Python `uuid.uuid4` baseline; parse/validate 5.28M/sec, 15.2× Python `uuid.UUID`; v7 2.02M/sec at its counter ceiling (no Python 3.12 stdlib baseline); 1,419 oracle cases vs Python `uuid`, 0 failures |

## Status

14 finished projects. The collection's publish milestone — three finished projects — is reached; unfinished work does not get listed here.

## How to run

Every project builds the same way:

```bash
cd projects/bpe-tokenizer
cargo test
cargo run --release --bin bench

cd ../jsonl-stats
cargo test
cargo build --release
python3 bench/run_bench.py

cd ../csv-profiler
cargo test
cargo build --release
python3 bench/run_bench.py

cd ../log-stats
cargo test
cargo build --release
python3 bench/run_bench.py

cd ../text-chunker
cargo test
cargo build --release
python3 bench/run_bench.py

cd ../md-linkcheck
cargo test
cargo build --release
python3 bench/run_bench.py

cd ../dedup-lines
cargo test
cargo build --release
python3 bench/run_bench.py

cd ../wordfreq
cargo test
cargo build --release
python3 bench/run_bench.py

cd ../sha256-tool
cargo test
cargo build --release
python3 bench/run_bench.py

cd ../json-flatten
cargo test
cargo build --release
python3 bench/run_bench.py

cd ../glob-match
cargo test
cargo build --release
python3 bench/oracle_check.py
python3 bench/run_bench.py

cd ../diff-lines
cargo test
cargo build --release
python3 bench/oracle_check.py
python3 bench/run_bench.py

cd ../base64-tool
cargo test
cargo build --release
python3 bench/oracle_check.py
python3 bench/run_bench.py

cd ../uuid-tool
cargo test
cargo build --release
python3 bench/oracle_check.py
python3 bench/run_bench.py
```

## Related work

The flagship runtime these projects feed into is **anvil**, a safe agent runtime in Rust, in its own repository.

## License

MIT
