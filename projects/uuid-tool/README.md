# uuid-tool

UUIDs (RFC 9562) implemented from scratch in pure std Rust — no external crates, no `unsafe` — as a library plus CLI: strict canonical parsing with exact error offsets, v4 and v7 generation from `/dev/urandom`, and inspection (version, variant, v7/v1/v6 timestamps). It generates v4 UUIDs at 6.24M/sec, **36.0× the Python `uuid.uuid4` baseline** (174k/sec), and parses/validates at 5.28M/sec, **15.2× Python's `uuid.UUID`** (348k/sec). Those ratios need their context, given in full below: Python pays an `os.urandom` syscall and an object allocation per generated UUID and parses in Python-level code, while the Rust side buffers randomness in 8 KiB blocks and parses bytes against a table — the gap is real for a user reaching for the stdlib, and it is mostly per-call overhead, not cleverness. v7 generation runs at 2.02M/sec with no Python baseline (Python 3.12's stdlib has no `uuid7`; it arrived in 3.14) — and that number is not CPU-bound: it sits exactly at the monotonic-counter ceiling described under Semantics.

Correctness first, as everywhere in this collection: the RFC 9562 v7 example, the v1 DNS-namespace vector and a v6 layout of the same instant, strict-rejection cases with pinned offsets, roundtrip property tests, v7 monotonicity under an injected clock (same-millisecond increments, backwards clock steps, counter exhaustion), uniqueness over 200,000 generated v4 and strict increase over 100,000 generated v7, and 1,419 oracle cases against Python's `uuid` module — all verified before any timing.

## Semantics

The rules, pinned by tests:

- **Strict canonical parsing only.** Exactly 36 bytes, hyphens at offsets 8/13/18/23, hex digits elsewhere (either case accepted, formatting always lowercase), version nibble 1–8 at offset 14, RFC variant (`10xx`, first hex digit of the fourth group `8`/`9`/`a`/`b`) at offset 19. The nil UUID (all zero) and max UUID (all `f`) are the two RFC 9562 exceptions and are accepted as-is. Every rejection names the exact 0-based byte offset: length first (offset = where the input ended, or 36 for the first extra byte), then hyphen/hex shape left to right, then version, then variant. Braces, `urn:uuid:` prefixes, hyphen-less and misplaced-hyphen forms, version 0 or 9–15, and non-RFC variants are all errors — Python's `uuid.UUID` accepts every one of those, and the oracle check pins them as deliberate divergences.
- **Generation.** v4 is 122 random bits with version/variant set. v7 is a 48-bit Unix-millisecond timestamp, a 12-bit counter in `rand_a`, and 62 random bits in `rand_b`. Randomness comes from `/dev/urandom` read in 8 KiB blocks (generation is Unix-only; parsing/formatting/inspection are portable). There is no name-based (v3/v5) or MAC-based (v1/v6) generation; those versions are parsed and inspected, not minted.
- **v7 monotonicity, exactly as far as it goes.** Within one generator (one CLI run, one library `Generator`), v7 UUIDs are strictly increasing as bytes and as canonical text: the counter is seeded randomly at each new millisecond and incremented for every further UUID in the same millisecond, and a backwards wall-clock step clamps to the last millisecond used rather than going down. If the counter would overflow within a millisecond, generation **waits** for the next millisecond instead of borrowing a future timestamp, so the embedded timestamp is never ahead of the wall clock at generation time (after a backwards step it can be ahead of the *new* wall time until the clock catches up). There is **no cross-process guarantee**: two generators in the same millisecond interleave by their random counter seeds and `rand_b` bits. The wait-on-overflow choice also caps sustained v7 throughput: a random 12-bit seed leaves 2,048 counter values of headroom on average per millisecond, so one generator tops out around 2.05M UUIDs/sec no matter how fast the machine is — the benchmark's 2.02M/sec is that ceiling, measured.
- **Inspection.** `parse`/`inspect` print canonical text, version (`none` for nil/max, mirroring Python), variant, and where defined: Unix-millisecond timestamp plus ISO 8601 UTC rendering (v7 directly; v1/v6 by converting Gregorian 100 ns ticks since 1582-10-15, truncating sub-millisecond ticks, negative before 1970), Gregorian tick count, clock sequence and node (v1/v6). Ordering is byte order, which for v7 is time order and matches canonical-text order.
- **CLI.** `gen [v4|v7] [-n N]`, `parse`/`inspect UUID...`, `validate [-q] [UUID...]` (arguments, or one per line from stdin with empty lines skipped and `\r\n` treated as line framing; surrounding spaces are *not* trimmed — they fail strict parsing at their offset). Validate prints `OK`/`INVALID …: <error with offset>` per UUID unless `-q`, and a `N valid, M invalid` summary on stderr. Exit codes: 0 success/all valid, 1 invalid UUID or I/O error, 2 usage error. A downstream pipe closing early (`| head`) exits 0 quietly.

## How it works

- **Parse** is one left-to-right pass over the 36 input bytes with a 256-entry hex-value table; hyphens are checked at their four offsets, nibbles are packed into 16 bytes, and version/variant are validated on the packed bytes so their error offsets (14 and 19) are constants. No allocation, no UTF-8 requirement — `parse_bytes` works on raw input lines, so a non-UTF-8 byte is reported as invalid hex at its offset.
- **Format** writes the 36 canonical bytes into a stack buffer from a hex-char table; the CLI appends the newline in the same buffer and writes through a 256 KiB `BufWriter`, so a batch is not a write syscall per UUID.
- **Generate** draws from a buffered `/dev/urandom` (8 KiB refills): 16 bytes per v4, 8 bytes of `rand_b` plus 2 seed bytes per new millisecond for v7. The monotonic-counter state machine (`V7State`) is pure — clock and seed are injected — which is what makes the same-millisecond, backwards-clock and exhaustion cases unit-testable without sleeping or mocking the system clock. The generator sleeps 100 µs and retries when the counter is exhausted for the current millisecond.
- **ISO 8601** conversion is the civil-from-days algorithm over `i64` milliseconds, handling pre-1970 v1 timestamps and years outside 0–9999 without a date crate.
- Everything is safe Rust over slices and fixed arrays; there is no `unsafe` and no target-specific code.

## Usage

```bash
cargo build --release

./target/release/uuid-tool gen v7 -n 1000
./target/release/uuid-tool inspect 017f22e2-79b0-7cc3-98c4-dc0c0c07398f
./target/release/uuid-tool validate < uuids.txt
```

Actual output:

```text
$ ./target/release/uuid-tool gen v7 -n 3
01a2d256-24f1-7d63-a8ef-f9b5fecb3ce4
01a2d256-24f1-7d64-a66b-e94bbbe2847b
01a2d256-24f1-7d65-8b1e-4b9bdeb4050a
$ ./target/release/uuid-tool inspect 017f22e2-79b0-7cc3-98c4-dc0c0c07398f
uuid: 017f22e2-79b0-7cc3-98c4-dc0c0c07398f
version: 7
variant: specified in RFC 9562 (10xx)
timestamp_unix_ms: 1645557742000
timestamp: 2022-02-22T19:22:22.000Z
$ printf '550e8400-e29b-41d4-a716-446655440000\n550e8400-e29b-01d4-a716-446655440000\n' | ./target/release/uuid-tool validate
OK 550e8400-e29b-41d4-a716-446655440000
INVALID 550e8400-e29b-01d4-a716-446655440000: invalid version 0 at offset 14 (expected 1-8)
(exit code 1; "1 valid, 1 invalid" on stderr)
```

Note the v7 counter in the first example: `7d63`, `7d64`, `7d65` — same millisecond, counter incrementing, so the lines sort in generation order.

## Benchmark

Data: 1,000,000 canonical v4 UUIDs (37,000,000 bytes with newlines) generated by `bench/gen_data.py` (seeded) into `/tmp`. `bench/run_bench.py` first verifies agreement — 100,000 Rust v4 and 100,000 Rust v7 lines parse in Python with correct version/variant and no duplicates, v7 strictly increasing with timestamps inside the generation window, 100,000 Python `uuid4` lines pass Rust `validate` cleanly, both validators report 1,000,000 valid / 0 invalid on the corpus and 999,000 / 1,000 with exit 1 on a mutated copy carrying exactly 1,000 non-hex corruptions — and only then times each implementation five times, interleaved, stdout to `/dev/null`, after one untimed warm-up run each. Generation is 1,000,000 UUIDs per run; parse/validate reads the 1M-line corpus from stdin in quiet mode (summary only), so it measures parsing, not per-line output formatting. Medians below.

Generate v4 (1,000,000 UUIDs):

| Implementation | Median wall time | UUIDs/sec |
|---|---|---|
| Rust (`uuid-tool gen v4`, release) | 0.160 s | 6.24M |
| Python (`bench/baseline.py`, `uuid.uuid4`) | 5.764 s | 0.174M |

Generate v7 (1,000,000 UUIDs, Rust only — Python 3.12 stdlib has no `uuid7`):

| Implementation | Median wall time | UUIDs/sec |
|---|---|---|
| Rust (`uuid-tool gen v7`, release) | 0.494 s | 2.02M |

Parse/validate (1,000,000 UUIDs from stdin, quiet):

| Implementation | Median wall time | UUIDs/sec |
|---|---|---|
| Rust (`uuid-tool validate -q`, release) | 0.189 s | 5.28M |
| Python (`bench/baseline.py`, `uuid.UUID` per line) | 2.872 s | 0.348M |

**Rust is 36.0× the Python baseline on v4 generation and 15.2× on parse/validate.** Individual runs: v4 generation Rust 0.161 / 0.157 / 0.160 / 0.160 / 0.233 s, Python 5.720 / 5.764 / 5.696 / 5.883 / 5.806 s; v7 generation Rust 0.523 / 0.494 / 0.503 / 0.480 / 0.481 s; validate Rust 0.138 / 0.152 / 0.212 / 0.189 / 0.261 s, Python 2.441 / 2.872 / 2.805 / 2.937 / 2.929 s. A first run of the whole benchmark on a busier VM gave lower absolutes everywhere (Rust v4 2.00M/sec, Python 71k/sec, ratio 28.1×; validate Rust 4.17M/sec, Python 213k/sec, ratio 19.6×) — absolute numbers move on a shared VM, the ordering and rough ratios are stable. The one number that did not move between runs is v7 generation (2.02M/sec both times), because it is set by the counter ceiling, not by CPU speed.

Why the ratios are this large, stated plainly: there is no C-accelerated path being beaten here, unlike the SHA-256 project. `uuid.uuid4()` is Python-level code making an `os.urandom(16)` syscall and allocating a `UUID` object per call; `uuid.UUID(text)` strips and re-splits the string in Python before an `int(x, 16)` conversion. The Rust side buffers randomness (one 8 KiB read per 512 v4 UUIDs), formats into a stack buffer, and parses with a byte table. A Python user who batches randomness themselves or uses a C extension would close much of the generation gap; against the stdlib as it is actually called, these are the numbers.

## Tests

33 tests (`cargo test`): the RFC 9562 v7 example (fields, timestamp, ISO rendering, rebuild-from-parts), the v1 DNS-namespace vector (Gregorian ticks, Unix ms, clock sequence, node), a v6 layout of the same instant, nil/max acceptance, uppercase normalization, all 32 version×variant-nibble combinations, strict rejection with pinned offsets (wrong length both ways, hyphen-less/braced/`urn:` forms, misplaced and missing hyphens at each position, non-hex including non-ASCII bytes, version 0/9/a/f at offset 14, variant 0/1/7/c/d/e/f at offset 19, version-before-variant precedence), roundtrip property tests on 20,000 seeded random UUIDs across all versions, byte-order equals text-order, v4/v7 bit-setting and masking vectors, variant classification from raw bytes, ISO 8601 known dates (epoch, pre-epoch, leap day, the 1582 Gregorian epoch), v7 counter state under an injected clock (same-millisecond increments without reseeding, backwards-clock clamping, exhaustion signalling wait instead of wrapping, seed masking, strict increase with decreasing `rand_b`), real-generator checks (200,000 v4 unique with correct shape, 100,000 v7 strictly increasing and unique, v7 timestamp inside the generation window), and CLI tests (gen counts and v7 ordering, inspect fields, validate stdin/arguments with exit codes and summary, usage errors exit 2, `--help`). `bench/oracle_check.py` adds 1,419 cases against Python's `uuid` (field-by-field agreement on valid UUIDs including 240 seeded random across all versions, both-reject structural cases, 9 pinned divergences, generated-output cross-checks, plus a 20,000-line bulk validate), and the benchmark script adds the cross-implementation verification described above.

## Failure modes and limits

- **Strict parsing rejects things other tools accept, by design.** Hyphen-less, braced and `urn:` forms, version 0 or 9–15, and non-RFC variants are errors here; Python's `uuid.UUID` accepts all of them. There is no lenient mode or flag: if your input comes in those shapes, normalize it before it reaches this tool rather than expecting a guess. `bench/oracle_check.py` pins these divergences so they stay deliberate.
- **v7 monotonicity is per generator, not global.** Two processes (or two `Generator` values) generating in the same millisecond produce interleaving sequences; only the timestamp prefix is comparable across processes. If you need a global order, one generator must own the stream, or the counter space must be partitioned — this tool does neither for you.
- **v7 throughput ceiling ~2.05M/sec per generator**, from the randomly-seeded 12-bit counter plus wait-on-overflow (see Semantics). Seeding the counter at zero would roughly double the ceiling and leak how many UUIDs were minted in the millisecond; borrowing future timestamps would remove the wait and make embedded timestamps lie. Both trades were rejected, and the cost is this cap.
- **Generation needs `/dev/urandom`** (Unix). On a platform without it, `gen` fails with an I/O error and exit code 1; parsing, formatting and inspection still work. There is no fallback PRNG — silently weaker randomness would be worse than failing.
- **No v1/v3/v5/v6 generation, no namespace/name hashing.** Those versions parse and inspect; minting them (MAC addresses, MD5/SHA-1 name hashing) is out of scope.
- **Timestamps are only as honest as the wall clock.** v7 embeds system time; a clock set wrong produces UUIDs stamped wrong (still monotonic within the generator). v1/v6 inspection converts the stored Gregorian ticks as-is, including the sub-millisecond truncation noted above.
- **Validate is line-shaped.** Input with embedded spaces, trailing spaces or blank-ish lines containing spaces fails strict parsing at the offending offset; only truly empty lines are skipped and only `\r\n` is treated as framing. Partial output on failure is inherent: `OK`/`INVALID` lines already printed stay printed, the exit code and stderr summary carry the verdict.

## Design decisions

- **Strict by default, no tolerance flag.** The collection's other parsers reject malformed input with positions rather than guessing; UUIDs in the wild arrive in half a dozen spellings of the same value, and accepting them all is how two spellings of one ID end up as two database keys. One canonical form in, one canonical form out.
- **Wait, don't borrow, on counter overflow.** RFC 9562 allows either; waiting keeps the embedded timestamp truthful at the cost of the throughput ceiling, which is measured and documented instead of hidden. The random counter seed is the same trade in miniature: a lower ceiling in exchange for not leaking per-millisecond mint counts.
- **Pure counter state, injected clock.** The monotonicity guarantee is the subtlest part of v7, so it lives in a small state machine that tests drive with fake time — same-millisecond, backwards-step and exhaustion behaviour are pinned by tests, not by hoping the real clock cooperates during a test run.
- **Buffered randomness, stated in the open.** Most of the generation ratio against Python is syscall and allocation overhead, so the README says so next to the headline instead of letting 36.0× imply a 36× better algorithm. There is no algorithm here; there is a buffer.
- **Python as oracle, divergences named.** Where strict parsing and Python disagree, the disagreement is a listed, tested divergence with the error offset pinned — the same pattern as the Base64 project's strict decode.

## License

MIT
