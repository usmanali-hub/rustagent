# base64-tool

Base64 (RFC 4648) implemented from scratch in pure std Rust — no external crates, no `unsafe` — as a streaming library plus a coreutils-shaped CLI. It encodes a 64 MiB file, wrapped at 76 columns like `base64(1)`, at 843 MB/sec, **8.19× the equivalent Python baseline** (`base64.encodebytes`, 103 MB/sec). That headline needs its context, which the benchmark section gives in full: Python's wrapped encoder is a Python-level loop over 57-byte lines, so the codec-only comparison (no wrapping, Python's C `b64encode`) is 820 vs 255 MB/sec, **3.22×**, and coreutils `base64 -w 0` sits between at 622 MB/sec. Decode runs at 545 MB/sec of input, 2.26× Python's C `b64decode` and coreutils `-d` (both ~241 MB/sec).

Correctness first, as everywhere in this collection: RFC 4648 section 10 vectors, roundtrip property tests on seeded random data at every length 0–300 and larger lengths in all length-mod-3 classes, streaming equality at chunk sizes down to 1 byte, strict-decode rejection cases with pinned error positions, and 1,004 oracle cases against Python's `base64` module plus byte-identical output to Python and coreutils on the 64 MiB benchmark file — all verified before any timing.

## Semantics

The rules, pinned by tests:

- **Standard and URL-safe alphabets** (RFC 4648 sections 4 and 5). `--url-safe` swaps `+/` for `-_`; padding is still emitted on encode and still required on decode. The alphabets are not mixed: `+` is invalid in URL-safe mode and `-` is invalid in standard mode.
- **Streaming, chunk boundaries invisible.** Encode carries at most 2 input bytes between 256 KiB reads; decode carries at most one partial 4-character group. A group, its padding, or a line break split across reads (pipes returning a few bytes at a time) behaves exactly as contiguous input. Padding is emitted only for the final partial group, never mid-stream. Memory is constant in the input size (peak RSS 11.1 MB on the 64 MiB benchmark file, same as coreutils).
- **Wrapping matches coreutils.** Default 76 columns, every line `\n`-terminated, empty input produces empty output (no lone newline). `--no-wrap` / `-w 0` emits no newlines at all, including no trailing one. Other widths work too, including widths that are not a multiple of 4, where a group can straddle a line break exactly as coreutils allows.
- **Decode is strict.** Invalid characters, misplaced padding (`=`, `Z===`, `Zm=v`), data after padding (`Zg==Zg==`), truncated unpadded input (`Zg`, `Zm9`), and non-canonical trailing bits (`Zh==` for `f`, where the unused bits of `h` are not zero) are all errors, each naming the 0-based input offset of the offending byte. Line breaks (`\n`, `\r`) are accepted anywhere as framing, since wrapped output has to decode. Spaces and tabs are rejected unless `--ignore-whitespace` is given explicitly; even then, every other invalid byte is still rejected.
- **One file or stdin** (`-` for stdin), output to stdout. Multiple files are a usage error rather than a silent concatenation, which would be ambiguous for an encoding. Exit codes: 0 success, 1 file or decode error, 2 usage error. A downstream pipe closing early (`| head`) exits 0 quietly. Flags that do not apply to the chosen mode (`-w` with `-d`, `--ignore-whitespace` when encoding) are usage errors, not silently ignored.
- The library offers one-shot `encode` / `encode_with_options` / `decode` alongside `encode_stream` / `decode_stream`, with typed `DecodeError` variants carrying positions.

## How it works

- **Encode** turns each 3 input bytes into two 12-bit indices and does two lookups in a 4,096-entry pair table (12 bits → the two output characters), built at compile time with a `const fn` per alphabet — 8 KiB of table, no runtime setup. Whole groups are encoded directly into a reusable output buffer; the wrapped path encodes line-sized segments (57 input bytes per 76-column line) and drops a newline between them, so wrapping costs no per-character work at the default width.
- **Decode** has two paths that must agree: a fast path that, at a group boundary, looks up four characters in a 256-byte value table and decodes the group directly (validity of all four is one check — values are 0–63 and the invalid marker is `0xFF`, so the OR of four values is under 64 exactly when all four are in the alphabet), and a per-byte state machine that owns every error case and position. Any byte that is not plain alphabet data — line break, padding, whitespace, invalid — falls through to the state machine, so the fast path can never change what is accepted or where an error points.
- Everything is safe Rust over slices and `chunks_exact`; there is no `unsafe` and no target-specific code, so the same source builds and behaves identically on any platform Rust supports.

## Usage

```bash
cargo build --release

./target/release/base64-tool file.bin > file.b64
./target/release/base64-tool -d file.b64 > file.bin
cat file.bin | ./target/release/base64-tool --no-wrap
./target/release/base64-tool --url-safe token.bin
```

Actual output:

```text
$ printf foobar | ./target/release/base64-tool
Zm9vYmFy
$ printf 'Zm9vYmFy\n' | ./target/release/base64-tool -d
foobar
$ printf '\xfb\xff\xfe' | ./target/release/base64-tool --url-safe --no-wrap
-__-
$ printf 'Zh==' | ./target/release/base64-tool -d
base64-tool: -: non-canonical encoding: unused trailing bits not zero in character at input offset 1
(exit code 1)
```

## Benchmark

Data: 67,108,864 bytes (64 MiB) of seeded pseudo-random bytes generated by `bench/gen_data.py` (seed 42) into `/tmp`; its wrapped encoding is 90,655,837 bytes. `bench/run_bench.py` first verifies agreement — 16 generated inputs (0 B, 1, 2, 3, 4, 5, 56, 57, 58, 59, 113, 114, 115 B, 1 KB, 64 KB, 1 MiB: every length mod 3 and both wrap boundaries) byte-identical to the Python oracle (`encodebytes`, `b64encode`, `urlsafe_b64encode`) and coreutils, decode roundtrips exact, then wrapped and no-wrap encode of the 64 MiB file byte-identical across Rust, Python and coreutils, and decode reproducing the original exactly in all three — and only then times each implementation five times, interleaved, stdout to `/dev/null`, after one untimed warm-up run each so every timed run reads from page cache. Throughput is input bytes per second. Medians below.

Encode, wrapped at 76 (the CLI default):

| Implementation | Median wall time | MB/sec | MiB/sec |
|---|---|---|---|
| Rust (`base64-tool`, release) | 0.080 s | 842.7 | 803.6 |
| Python (`bench/baseline.py`, `base64.encodebytes`) | 0.652 s | 102.9 | 98.1 |
| coreutils `base64` 9.4 | 0.160 s | 418.6 | 399.2 |

Encode, no wrap (codec only):

| Implementation | Median wall time | MB/sec | MiB/sec |
|---|---|---|---|
| Rust (`base64-tool --no-wrap`, release) | 0.082 s | 820.2 | 782.2 |
| Python (`bench/baseline.py`, `base64.b64encode`) | 0.264 s | 254.6 | 242.8 |
| coreutils `base64 -w 0` 9.4 | 0.108 s | 622.1 | 593.3 |

Decode, wrapped input (90,655,837 bytes in, 64 MiB out):

| Implementation | Median wall time | MB/sec | MiB/sec |
|---|---|---|---|
| Rust (`base64-tool -d`, release) | 0.166 s | 545.2 | 520.0 |
| Python (`bench/baseline.py`, `base64.b64decode`) | 0.375 s | 241.6 | 230.4 |
| coreutils `base64 -d` 9.4 | 0.376 s | 241.2 | 230.1 |

**Rust is 8.19× the Python wrapped baseline, 3.22× the Python C codec unwrapped, and 2.26× on decode; against coreutils the margins are 2.01×, 1.32× and 2.26×.** Individual runs: wrapped encode Rust 0.107 / 0.056 / 0.080 / 0.053 / 0.118 s, Python 0.900 / 0.652 / 0.610 / 0.691 / 0.579 s, coreutils 0.267 / 0.141 / 0.173 / 0.160 / 0.136 s. A repeat of the whole benchmark on a busier VM gave lower absolutes everywhere (Rust 743 / 666 / 287 MB/sec across the three operations, Python 100 / 179 / 131, coreutils 328 / 422 / 172) with ratios of 7.45×, 3.72× and 2.19× against Python — absolute numbers move on a shared VM, the ordering and rough ratios are stable. Peak RSS was 11.1 MB for Rust in both directions, 12.3 / 11.4 MB for Python, 11.4 / 11.1 MB for coreutils: all three stream, so the gaps are codec, not buffering.

Why Rust wins here when it loses the SHA-256 project by 5×: there is no hardware instruction for Base64 the way SHA-NI exists for SHA-256. Python's `b64encode`/`b64decode` are C (`binascii`), but plain table-driven C with no SIMD path in either baseline, and coreutils is the same shape — so a scalar Rust loop with a wider table (12-bit pairs instead of per-character lookups) and no per-line overhead competes on equal footing and comes out ahead. The 8.19× wrapped figure is real but flatters: most of it is `encodebytes` looping in Python over ~1.2 million 57-byte lines, which is exactly what a Python user reaching for the stdlib wrapped encoder pays, and exactly why the no-wrap codec-only table is reported next to it. The Python baseline streams in the same chunk shape as the Rust tool, so neither side wins on I/O shape.

## Tests

33 tests (`cargo test`): the seven RFC 4648 section 10 vectors in both directions, known binary vectors (including `+//+` vs `-__-` for the same bytes), padding shape by length mod 3, roundtrip property tests on seeded random data at every length 0–300 in both alphabets plus larger lengths (999–65,537, all mod-3 classes) and all 256 byte values, wrapping at 76 (57/58/114-byte boundaries, no blank final line, empty input), no-wrap and custom widths (1, 4, 5, 8, 100) with line-shape checks, line-break framing acceptance, strict rejection of spaces/tabs with the explicit `--ignore-whitespace` opt-in, invalid characters with pinned positions (counting line breaks), each alphabet rejecting the other's characters, bad padding, data after padding, truncated unpadded input, non-canonical trailing bits, streaming encode/decode equality at read chunk sizes 1–4096 across lengths and options, decode error position across chunk boundaries, a 1,000,003-byte streaming roundtrip, and CLI tests: stdin encode/decode, wrap flags (`-w 4`, `-w0`, `--wrap=8`), whitespace flag, invalid input exit 1, URL-safe roundtrip, file input, missing file exit 1, usage errors exit 2, and `--help`. `bench/oracle_check.py` adds 1,004 cases against Python's `base64` (142 lengths × encode/decode modes, byte-identical), and the benchmark script adds the cross-implementation verification described above.

## Failure modes and limits

- **Strict decode rejects things other tools accept, by design.** Non-canonical trailing bits (`Zh==`), unpadded input (`Zg` — coreutils decodes it and then errors; Python's `b64decode` raises), and embedded spaces without `--ignore-whitespace` (Python with `validate=False` silently discards them) are all errors here. There is no flag to accept unpadded or non-canonical input; if you need to decode JWT-style unpadded URL-safe data, this tool will refuse it rather than guess. `bench/oracle_check.py` pins these divergences so they stay deliberate.
- **Line breaks are accepted anywhere**, including inside a group and between the two `=` of a padded ending (`Zg\n==` decodes). That is the framing leniency wrapped output needs, stated plainly: decode does not check that line breaks fall on 76-column boundaries. `--ignore-whitespace` adds spaces and tabs only — not vertical tab, form feed, or non-breaking space.
- **Partial output on decode error.** Decoding streams, so groups before the offending byte are already written when the error is reported with exit code 1. Do not use the output of a failed decode; there is no transactional mode that buffers the whole result to validate first.
- **No MIME headers, no base32/base16, no `--ignore-garbage`.** One encoding, done strictly. Garbage in the input is an error with a position, never skipped.
- **Not constant-time.** Table lookups are data-dependent, as in the baselines. Base64 is an encoding, not encryption; do not treat encoded output as protected, and do not use this where timing side channels on secret data matter.
- **Wrap widths that are not a multiple of 4** take a slower per-character path (correct, and matching coreutils output shape, but not the fast segment path). The default 76 and `--no-wrap` are the fast paths.
- The benchmark file is page-cache-resident after warm-up, so the numbers are codec throughput, not disk throughput. On cold storage all three implementations converge toward disk speed and the gaps shrink.

## Design decisions

- **Strict by default, tolerance by explicit flag.** The collection's other parsers reject malformed input with positions rather than guessing; Base64 in the wild is full of silently-accepted variants, and accepting two spellings of the same bytes (`Zg==`/`Zh==`) is how canonicalization bugs start. Whitespace tolerance exists, but only when the caller asks for it by name.
- **Wrapped and no-wrap numbers both reported.** The wrapped Python baseline is the honest like-for-like CLI comparison and also the flattering one; publishing only 8.19× without the 3.22× codec-only figure next to it would overclaim, so both tables ship.
- **Fast path subordinate to the state machine.** Decode speed comes from a group-at-a-time path that handles only plain alphabet data and defers everything else — every error, every position — to one per-byte state machine. There is exactly one definition of what is valid.
- **Coreutils-shaped CLI** (76-column default, `-w`, `-d`, stdin by default) so output diffs byte-for-byte against the reference tool, which is also what makes the benchmark verification exact. Where it differs from coreutils — strictness, one file only, mode-inapplicable flags as errors — the difference is deliberate and documented above.
- **Streaming API first, one-shot as a wrapper**, matching the rest of the collection: files are never loaded whole, and chunk-boundary correctness is tested at 1-byte reads rather than assumed.

## License

MIT
