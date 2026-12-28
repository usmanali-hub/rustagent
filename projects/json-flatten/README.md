# json-flatten

Flatten nested JSON to dotted-path `key=value` lines — hand-written recursive-descent parser in pure std Rust, no serde, no DOM: leaves are written as they are parsed. 10.3M leaves/sec on a 43.9 MB corpus of 100k nested records, 21.6× an equivalent Python baseline (`json.load` + recursive flatten) doing the same work, with byte-identical stdout and stderr in every mode tested, and 44 MB peak memory against the baseline's 713 MB.

The input document is read whole (it is one JSON document; see limits), but nothing per-node or per-leaf is retained: one path buffer that grows and truncates with depth, one scratch buffer for strings that contain escapes, and the output buffer. The Python baseline, by contrast, materializes the input, the full DOM, and the full list of output lines before writing anything — that, plus a Python function call per node in the flatten walk, is where the gap comes from.

## Semantics

The rules, pinned by tests:

- **Objects join keys with `.`; arrays use dotted decimal indices.** `{"a":{"b":[1,2]}}` flattens to `a.b.0=1`, `a.b.1=2`. Document order is preserved.
- **String values are JSON-quoted** and canonically escaped, so `"123"` vs `123` and `"null"` vs `null` stay distinguishable. Escapes are decoded (`\uXXXX` including surrogate pairs, `\/`, `\"`, …) and re-encoded minimally: only `"`, `\` and control characters are escaped; other Unicode is emitted as literal UTF-8. A string with no escapes is copied from the input as-is, since it is already canonical.
- **Numbers keep their exact literal text.** `1.0`, `1e2`, `-0`, `1.50E-3` and integers far beyond f64/i64 precision survive unchanged. The literal is validated against the JSON number grammar but never converted to a float, so there is no rounding and no reformatting.
- `true`, `false` and `null` are emitted as-is.
- **Empty containers are leaves:** `a={}` / `a=[]`. Without this they would vanish from the output entirely.
- **Root values:** a root scalar is just its value (`42`, `"hi"`); a root array's elements are `0=...`, `1=...`; a root empty container is `{}` / `[]`.
- **Duplicate keys are all emitted, in input order.** There is no map to collapse them into, so `{"a":1,"a":3}` gives `a=1` then `a=3`.
- **Keys are escaped in the path** so paths stay unambiguous: `\` → `\\`, `.` → `\.`, `=` → `\=`, newline/CR/tab → `\n`/`\r`/`\t`, other control characters → `\u00XX`. Ordinary keys pass through unchanged, and a nested `a` → `b` (`a.b=1`) cannot collide with a flat key `a.b` (`a\.b=2`). An empty key is an empty segment (`{"":1}` → `=1`, `{"a":{"":2}}` → `a.=2`).
- **Depth limit 512.** The root value is depth 1; a value nested deeper than 512 is a clean parse error with a byte offset, never a stack overflow. 512 nested arrays flatten fine; 513 (or 10,000) error cleanly.
- Stats go to stderr (suppress with `--quiet`; `--stats` turns them back on, last flag wins): bytes in, leaves emitted, max depth, and counts of objects/arrays/strings/numbers/bools/nulls. Exit codes: 0 success (including a downstream pipe closing early, e.g. `| head`), 1 parse or I/O error, 2 usage error. Invalid JSON reports the byte offset of the problem; leaves already emitted before the error stay emitted (streaming output may be partial — see limits).

## How it works

- One recursive-descent pass over the input bytes. Entering a child appends its segment (escaped key or decimal index) to a single path buffer; leaving truncates the buffer back. A leaf writes `path=value` immediately. No DOM, no per-node allocation: the only buffers are the input, the path, a decode scratch reused for escaped strings, and a 256 KB output buffer.
- Strings are scanned once. No escapes → the input slice, quotes included, is already the canonical output and is written directly. Escapes → decode into the scratch buffer (validating every escape, combining surrogate pairs, rejecting lone surrogates) and re-encode minimally. Raw string bytes must be valid UTF-8 and contain no unescaped control characters.
- Numbers are grammar-checked and emitted as the input slice. Literals (`true`/`false`/`null`) are matched exactly; trailing junk after any value is an error.
- The depth check runs before recursing, so hostile nesting (`[[[[…` × 100,000) hits the limit error at depth 513 instead of overflowing the stack.

## Usage

```bash
cargo build --release

./target/release/json-flatten data.json
cat data.json | ./target/release/json-flatten --quiet
./target/release/json-flatten data.json -o flat.txt
```

Actual output (stats on stderr):

```text
$ printf '{"user":{"name":"ada","tags":["math","code"],"address":{"city":"London"}},"active":true,"score":9.50,"note":null,"extra":{}}' | ./target/release/json-flatten
user.name="ada"
user.tags.0="math"
user.tags.1="code"
user.address.city="London"
active=true
score=9.50
note=null
extra={}
bytes in: 124  leaves: 8  max depth: 4  objects: 4  arrays: 1  strings: 4  numbers: 1  bools: 1  nulls: 1
```

## Benchmark

Data: 43,888,743 bytes (~43.9 MB), a JSON array of 100,000 records generated by `bench/gen_data.py` (seed 42, byte-identical every run): each record has nested objects (`address.geo`, `meta`), arrays of objects (`items`), string arrays (`tags`), integers, floats, booleans, nulls, and occasional empty containers — 2,630,549 leaves, max depth 5, 65,900,950 bytes of output. `bench/run_bench.py` first verifies byte-identical stdout **and** stderr against the Python baseline in three modes (default, `--stats`, `--quiet`), then times `--quiet` five times each, interleaved, stdout to `/dev/null`; medians below.

| Implementation | Median wall time | Leaves/sec | MB/sec |
|---|---|---|---|
| Rust (`json-flatten`, release) | 0.256 s | 10,273,983 | 171.4 |
| Python (`bench/baseline.py`, stdlib) | 5.529 s | 475,753 | 7.9 |

**Speedup: 21.60×.** Individual runs in the final verification: Rust 0.312 / 0.221 / 0.239 / 0.256 / 0.256 s; Python 6.041 / 5.439 / 6.058 / 5.529 / 5.468 s. An earlier repetition of the same code under heavier shared-VM contention (both implementations slowed, Python more) gave 24.45×; the table reports the final verification run. Absolute numbers on a shared VM move run to run; the ratio is the durable part, and even it moves when contention hits the two implementations unevenly.

Peak memory on this corpus, measured via child-process `ru_maxrss` in a separate untimed run per implementation (a fresh wrapper reports its one child's peak): Rust 44.0 MB, Python 713.0 MB. The Rust figure is essentially the 43.9 MB input held whole plus buffers — no DOM, no output list. The baseline holds the input bytes, the DOM (605k dicts, 305k lists, 2.6M scalars), and 2.63M output lines plus their join.

Stated plainly: this is the largest speedup in the collection, and it is not because the Rust parser is exotic. The Python baseline's parse step is the C scanner behind `json.load`, but everything after it is per-node Python: a recursive walk over 3.5M nodes, a string re-encode per string value, a path join per leaf — plus `parse_int`/`parse_float` hooks (a Python call per number) that exist only to preserve number literals, which is the price of identical output. Flattening has no C shortcut in the stdlib the way regex tokenizing or `hashlib` do, so the baseline pays full Python bytecode cost per node while the Rust tool pays a few dozen instructions. The baseline is still written to be strong (C scanner, C string encoder, `str.translate` key escaping with an identifier fast path, lines joined once); a corpus of mostly long strings or one giant flat array would narrow the gap, and a tiny input would erase it into process startup.

## Tests

28 tests (`cargo test`): nested objects and dotted array indices, mixed arrays of objects, root scalars/array/empty containers, empty containers as leaves, string quoting keeping types distinct, escape canonicalization (`\u0041`, `\/`, `\"`, `\\`, control characters), `\uXXXX` and surrogate-pair decoding to literal UTF-8, lone high/low surrogates as errors, number literals preserved (`1.0`, `1e2`, `-0`, 30-digit integers), duplicate keys all emitted in order, dotted/`=`/backslash/newline keys escaped with no collision against real nesting, empty and Unicode keys, key escapes decoded before path escaping, depth exactly at the 512 limit accepted and 513/612/10,512 rejected cleanly (arrays and objects), exact stats, whitespace handling, insertion order, byte offsets on errors, malformed inputs (trailing commas, unquoted keys, missing colon/comma, truncated literals, mismatched brackets, BOM), malformed numbers (`01`, `+1`, `.5`, `1.`, `1e`), malformed strings (unterminated, bad escapes, raw control characters), invalid UTF-8 in a string, partial output before an error, a 100k-element flat array, and a deeply mixed document end to end.

## Failure modes and limits

- **The input is held whole.** Leaves stream out as parsed and no DOM is built, so memory is roughly the input size plus O(depth + longest string) — but a 4 GB JSON file still needs 4 GB. True chunked streaming would need the parser to handle tokens split across chunk boundaries; that is a different, larger project, and the current memory behavior is stated rather than hidden.
- **Partial output on parse error.** Because leaves are emitted during the parse, invalid JSON late in the document leaves the earlier leaves on stdout (or in the `-o` file) before the error is reported on stderr with exit 1. Consumers that need all-or-nothing should check the exit code before using the output. The Python baseline, which parses fully before emitting, produces no partial output — one of the two places the implementations observably differ.
- **Duplicate keys:** emitted all, in order (above). The Python baseline cannot match this — `json.load` builds a dict, so duplicates collapse to the last value. The benchmark corpus has no duplicates, which is why verification is byte-identical there; on duplicate-heavy input the outputs differ by design, in the Rust tool's favor if you want every occurrence.
- **Depth is capped at 512** (root = 1). Legitimate documents nested deeper than that are rejected with a clean error rather than flattened. The cap exists so recursion depth is bounded and hostile input cannot overflow the stack; raising it is a one-line change to `MAX_DEPTH` with a correspondingly deeper stack.
- **Dotted keys are escaped, not literal** (`a\.b`), which keeps paths unambiguous and reversible but means consumers must unescape `\.`, `\=`, `\\` and the control escapes to recover exact keys. Keys are otherwise emitted as decoded UTF-8, including spaces and punctuation.
- **Numbers are literals, not values.** `1.0` and `1` and `1e0` are three different outputs, and no range or precision check is done beyond the grammar — `1e999999` flattens happily. If you need numeric normalization, that is a downstream step.
- **One document per run.** JSON Lines / concatenated documents are trailing-characters errors, not multiple outputs. A UTF-8 BOM is likewise rejected (it is not JSON whitespace), as is invalid UTF-8 inside strings; UTF-16 input is not detected or transcoded.
- The benchmark corpus is synthetic (seeded records, short ASCII strings, max depth 5, no duplicate keys, no escaped characters in strings). Real documents with long strings, deep nesting, heavy escaping or many duplicate keys shift both implementations; the exact ratio will differ.

## Design decisions

- **No DOM, leaves during parse**, because flattening never needs random access to the document — building a tree first would be pure overhead in time and memory, and it is what makes duplicate keys and partial output behave the way they do (both stated above).
- **Literal numbers over float conversion**, because flattening is a reshaping tool: silently turning `1.50` into `1.5` or a 30-digit ID into `1.2345678901234568e29` destroys information the consumer may need. The cost is that equal numbers can print differently; that is the input's distinction, preserved.
- **Quoted strings and escaped keys**, so the output is unambiguous: types are distinguishable from the text alone, and a path can be split on unescaped dots and unescaped back to the exact key sequence.
- **Empty containers as leaves**, because dropping them loses the difference between "present but empty" and "absent" — usually the exact thing you are flattening to inspect.
- **A hard depth limit with a clean error** over unbounded recursion, which would stack-overflow on hostile input. An explicit-stack parser could lift the limit (the path buffer is already heap-allocated), at the cost of more code; 512 is far beyond real-world nesting, so the simple recursive parser plus the limit is the right trade.
- **Std only, hand-rolled parser.** The grammar is small, the error offsets and literal preservation are easier to guarantee without a crate, and there is no dependency to audit.
- **Stats on stderr, always** (unless `--quiet`), so stdout stays a clean pipe while the run still reports what it saw.

## License

MIT
