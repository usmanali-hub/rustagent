# glob-match

Glob pattern matching engine and CLI in pure std Rust — `*`, `?`, character classes, `**` path segments, backslash escapes, compiled once and matched with a dynamic program that cannot blow up on pathological patterns. 7.68M lines/sec scanning 1M path-like strings against six patterns, 3.10× an equivalent Python `fnmatch` baseline with byte-identical output verified before timing, 11.4 MB peak memory against the baseline's 101.3 MB, and 0 disagreements with `fnmatch.fnmatchcase` across 948,276 oracle cases on the shared subset.

## Semantics

The rules, pinned by tests:

- **`*` matches any sequence, `?` any single character, `[...]` one character from a class** — sets (`[abc]`), ranges (`[a-z]`), negation with either `[!abc]` or `[^abc]`. `]` is a literal member when first (`[]a]`, `[!]a]`), `-` is literal when first or last (`[-a]`, `[a-]`), `[a-c-e]` is {a–c, `-`, e}, and `[--0]` is the range `-`..`0`.
- **By default `*`, `?` and classes match `/`**, exactly like Python's `fnmatch.fnmatchcase`, so `*.rs` matches `src/deep/main.rs`. With `--path` (library: `Options { literal_separator: true }`) they stop at `/` like a shell, and only `**` crosses it: `src/*.rs` then matches `src/main.rs` but not `src/utils/main.rs`.
- **`**` as a complete path segment matches zero or more segments:** `**/*.rs` matches `main.rs`, `src/main.rs` and `a/b/c/main.rs`; `a/**/b` matches `a/b`, `a/x/b`, `a/x/y/b`; `a/**` matches `a`, `a/` and `a/x/y`; a bare `**` matches everything. Repeated `**` segments collapse (`a/**/**/b` = `a/**/b`). A `**` that is not a complete segment behaves like `*` (`a**b` = `a*b`), and runs of three or more stars collapse to `*` (`a/***` still requires the slash).
- **`\x` is a literal `x`**, inside classes too: `\*`, `\[`, `\\`, `[\]]`, `[a\-c]` (not a range). A trailing lone `\` is a compile error.
- **Matching is case-sensitive and over Unicode scalar values (`char`)**, not bytes and not grapheme clusters: `?` matches `é` and `🦀`, but a flag (two scalars) needs `??`. There is no case-folding option.
- **No brace expansion and no POSIX classes:** `{a,b}` is literal text; `[[:alpha:]]` is a class containing `[`, `:`, `a`, `l`, `p`, `h` followed by a literal `]`.
- **Invalid patterns are clean errors with a character position, never panics:** unterminated class (`[abc`, and also `[]` / `[!]` where the `]` is a literal first member), reversed range (`[z-a]`), trailing backslash.
- **CLI, grep-shaped:** `glob-match [OPTIONS] PATTERN [FILE...]` prints matching lines (prefixed `FILE:` when more than one file), reads stdin when no file or `-` is given, and `--dir DIR` matches directory entry names instead (`-r` walks subdirectories and matches relative paths with `/` separators, sorted; symlinked directories are listed but not followed). `-c` count only, `-q` quiet, `-v` invert, `--path` as above, `--` for patterns starting with `-`. Exit codes: 0 at least one match, 1 no match, 2 error (invalid pattern, unreadable input, usage); an error takes precedence over matches. Input must be UTF-8; `\r\n` is treated as the line ending.

### Where this differs from Python `fnmatch`

Deliberate differences, all excluded from the oracle corpus below and covered by unit tests instead: `**` zero-segment matching (fnmatch's `**/*.rs` requires a slash and does not match `main.rs`); backslash escapes (fnmatch treats `\` as a literal character); `[^abc]` negation (fnmatch treats `^` as a class member); reversed ranges and `[]`/`[!]` are errors here (fnmatch never-matches / treats them as literals). Everything else agrees, including `*`/`?`/classes crossing `/` in default mode.

## How it works

- The pattern compiles to a token list (`Lit`, `AnyChar`, `Star`, three `**`-segment token kinds, `Class`). Matching is a dynamic program over tokens × text characters with two boolean rows: O(tokens × chars) time, O(chars) extra space, buffers reused across lines via `Scratch`. There is no recursion and no backtracking search, so `*a*a*a*a*a*a*a*a*a*a*b` against 100,000 `a`s — exponential for a naive recursive matcher — finishes in milliseconds (a test shows the naive matcher exhausting a 200,000-step fuel budget on a 40-character version of the same case while the DP answers instantly).
- Cheap rejections run before the DP: minimum-length check, leading-literal prefix and trailing-literal suffix comparison, and a substring search for the longest interior literal run (`test` in `*test*.rs`). All are sound for any match; the DP still decides everything they let through.
- ASCII pattern + ASCII text matches byte-wise without collecting `char`s; anything non-ASCII takes the `char` path. The CLI streams lines through a reused buffer and a 256 KB output buffer; it never holds the input.

## Usage

```bash
cargo build --release

printf 'src/main.rs\nsrc/utils/helper.rs\ndocs/guide.md\ntests/test_main.rs\n' \
  | ./target/release/glob-match --path 'src/**/*.rs'
# src/main.rs
# src/utils/helper.rs

./target/release/glob-match '*.rs' file-list.txt
./target/release/glob-match -c '*test*.rs' file-list.txt
./target/release/glob-match --dir . -r '**/*.rs'
```

Library:

```rust
use glob_match::Pattern;

let pattern = Pattern::compile("src/**/*.rs")?;
assert!(pattern.is_match("src/main.rs"));
assert!(pattern.is_match("src/utils/helper.rs"));
```

## Benchmark

Data: 1,000,000 path-like lines (19,664,111 bytes) generated by `bench/gen_data.py` (seed 42, byte-identical every run, stored in `/tmp`, not in the repo): weighted source-tree directories, module-ish stems (some `test_`-prefixed or numbered), weighted extensions, ~5% top-level files so `**` zero-segment matches occur. `bench/run_bench.py` first verifies byte-identical matched-line output **and** identical `-c` counts against the Python baseline for every pattern, then times `-c` mode three times each, interleaved; medians below. The baseline (`bench/baseline.py`) is `fnmatch.translate` + `re.compile` — what `fnmatchcase` runs underneath, minus its per-call cache lookup — reading and splitting the whole file up front, then a tight regex loop. The two `**` patterns are rewritten to their fnmatch equivalents (`**/*.py` → `*.py`, `crates/**/*.rs` → `crates/*.rs`, valid because fnmatch `*` crosses `/`); the byte-identical verification is what proves the equivalence on this corpus.

| Pattern | Matches | Rust median | Rust lines/sec | Python median | Python lines/sec | Speedup |
|---|---|---|---|---|---|---|
| `*.rs` | 450,292 | 0.157 s | 6,371,620 | 0.432 s | 2,314,826 | 2.75× |
| `src/*.rs` | 170,526 | 0.136 s | 7,334,794 | 0.368 s | 2,718,476 | 2.70× |
| `**/*.py` | 200,120 | 0.124 s | 8,049,200 | 0.403 s | 2,480,288 | 3.25× |
| `*test*.rs` | 155,248 | 0.166 s | 6,010,605 | 0.555 s | 1,801,696 | 3.34× |
| `crates/**/*.rs` | 75,741 | 0.114 s | 8,807,525 | 0.343 s | 2,915,470 | 3.02× |
| `docs/*.md` | 9,999 | 0.084 s | 11,909,717 | 0.322 s | 3,107,452 | 3.83× |
| **Overall (sum of medians)** | | **0.781 s** | **7,678,572** | **2.423 s** | **2,476,405** | **3.10×** |

Python wins on no pattern here, but the margin is the smallest in this collection so far, and that is expected: the baseline's inner loop is a C regex engine, and what Python pays is the per-line loop, the whole-file read/split, and interpreter startup — not the matching itself. The Rust side pays line streaming plus the DP; patterns with a long literal prefix (`docs/*.md`) reject almost everything on the prefix check and run fastest, while `*test*.rs` (no prefix, interior-literal prefilter only) is the slowest Rust pattern. An earlier repetition of the same code under heavier shared-VM contention gave 2.91× overall (5.60M vs 1.92M lines/sec); absolute numbers move run to run, the roughly 3× ratio is the durable part.

Peak memory for `*.rs`, measured via child-process `ru_maxrss` in a separate untimed run: Rust 11.4 MB, Python 101.3 MB. The baseline holds the file text, the 1M-element line list, and the matched-line list; the Rust tool holds one line buffer, the DP rows, and its I/O buffers.

Correctness oracle (`bench/oracle_check.py`, seed 20261229): 426 patterns (26 fixed edge cases + 400 generated) × 2,226 strings (fixed edge cases + generated, including `/`, empty pattern/string, classes, negation, ranges, `]`/`-` class edges, literal braces) = **948,276 cases, 0 disagreements** with `fnmatch.fnmatchcase`, compared as exact matched-line lists per pattern. The deliberate differences listed above are excluded from that corpus by construction.

## Tests

32 tests (`cargo test`): literal exactness and case sensitivity, `*` crossing `/` and matching empty, `?` single-char, class sets/ranges/both negations, class edge members (`]`, `-` first/last/between, `[--0]`, `[*?]`), escapes inside and outside classes, empty pattern/text, `**` leading/middle/trailing/bare segments, non-segment `**` collapsing to `*`, repeated `**` segments, 3+ star runs, `--path` mode stopping `*`/`?`/classes at `/` while `**` still crosses, literal braces, Unicode char (not byte, not grapheme) matching, invalid patterns as positioned errors (`[abc`, `[]`, `[!]`, `[z-a]`, trailing `\`), the pathological-pattern performance guard (100k `a`s), the naive-recursive-matcher blowup contrast, scratch-buffer reuse across lengths, interior-literal prefilter semantics, and CLI behavior: stdin match/no-match exit 0/1, invalid pattern and missing file exit 2 without panic, usage error vs `--help`, `-c`/`-v`/`-q`/combined flags, `--path`, patterns starting with `-` via `--`, multi-file `FILE:` prefixes and per-file counts, `--dir` and recursive `--dir` with `--path`, and CRLF / missing-final-newline input.

## Failure modes and limits

- **No brace expansion** (`{a,b}`), **no POSIX classes** (`[[:alpha:]]`), **no extglob** (`+(...)`, `!(...)`), **no case-insensitive mode**. Patterns using them match literally or not at all, as documented above — they do not error, so a shell habit can silently match nothing. Invalid syntax that *does* error: unterminated class, reversed range, trailing backslash.
- **Default mode is fnmatch, not shell:** `*` crosses `/` unless `--path` is given. This is the single most surprising behavior for path work; the flag exists because both semantics are wanted in different places, and the default was chosen for fnmatch agreement.
- **`**` is permissive about empty segments:** `a/**/b` matches `a//b`, and `**/foo` matches `/foo`. Paths with doubled or leading slashes are degenerate input; the matcher does not police them.
- **Unicode is scalar-based:** `?` is one `char`, so combining sequences and ZWJ emoji need one `?` per scalar. No normalization is done — `é` as one scalar and `e` + combining accent are different strings and do not match each other.
- **CLI input is UTF-8 lines.** A file with invalid UTF-8 stops that file with an error (exit 2) after any lines already printed; there is no byte-oriented mode. Directory entry names that are not valid UTF-8 are matched lossily (replacement characters). A final line without `\n` still counts; `\r\n` endings have the `\r` stripped, a lone trailing `\r` on the last line does not.
- **The DP is O(tokens × chars) per string**, which is the guarantee that kills the exponential case, but a pattern with thousands of tokens against megabyte lines is still quadratic in that product. The prefilters reject most non-matches first; a pattern engineered to pass them (long interior literal present, suffix matching) pays the full DP.
- The benchmark corpus is synthetic (seeded path-like lines, ~20 bytes average, ASCII). Longer lines, Unicode text (char path), or patterns with many classes shift both implementations; the exact ratio will differ.

## Design decisions

- **DP over greedy two-pointer backtracking.** The classic greedy wildcard algorithm is faster on easy patterns but its worst case and its interaction with `**`-segment tokens and `--path` classes are harder to bound and to prove. The DP handles every token kind in one uniform transition table, is trivially O(tokens × chars), and the prefilters recover most of the easy-pattern speed anyway.
- **`**` compiled to segment tokens, not expanded into alternation.** `**/`, `/**/`, `/**` each get one DP transition, so zero-segment matching is exact and repeated `**` segments collapse at compile time instead of multiplying states.
- **fnmatch-compatible default, shell semantics as an option.** Agreement with a widely used oracle is worth more than shell familiarity as the default, and it makes the correctness claim checkable on ~1M generated cases instead of asserted.
- **Errors over silent never-match for malformed patterns.** `[z-a]` and `[abc` are almost certainly author mistakes; a positioned compile error surfaces them at startup instead of as an empty result set. The cost is the documented fnmatch differences.
- **Std only, no regex crate.** The token set is small, the DP is ~100 lines, and there is no dependency to audit; a regex translation would also re-import backtracking risk through the regex engine's own choices.

## License

MIT
