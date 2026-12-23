#!/usr/bin/env python3
"""Benchmark text-chunker (Rust, release) against the Python baseline.

Generates the seeded ~20 MB corpus if needed, verifies the two JSONL
outputs agree exactly (every field of every chunk) for all three
strategies on the full corpus, then times each implementation 5 times on the full corpus
(sentence, chunk-size 1000, overlap 100), interleaved, and reports
median wall time, MB/sec, chunks/sec and speedup with ranges.
Exits non-zero if the outputs disagree.

Prerequisite: cargo build --release
"""

import json
import os
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
DATA = "/tmp/text-chunker-bench.txt"
RUST_BIN = os.path.join(PROJECT, "target", "release", "text-chunker")
RUNS = 5
ARGS = ["--strategy", "sentence", "--chunk-size", "1000", "--overlap", "100"]


def run(cmd):
    proc = subprocess.run(cmd, capture_output=True)
    if proc.returncode != 0:
        print(f"command failed: {' '.join(cmd)}\n"
              f"{proc.stderr.decode('utf-8', 'replace')}", file=sys.stderr)
        sys.exit(1)
    return proc.stdout


def parse_jsonl(raw):
    return [json.loads(line) for line in raw.decode("utf-8").splitlines()]


def check_agree(label, path, extra_args):
    rust = parse_jsonl(run([RUST_BIN, path] + extra_args))
    py = parse_jsonl(run([sys.executable, os.path.join(HERE, "baseline.py"),
                           path] + extra_args))
    if rust != py:
        print(f"OUTPUT MISMATCH ({label}): rust {len(rust)} chunks, "
              f"python {len(py)} chunks")
        for i, (r, p) in enumerate(zip(rust, py)):
            if r != p:
                print(f"  first difference at chunk {i}:")
                print(f"    rust:   { {k: r[k] for k in r if k != 'text'} }")
                print(f"    python: { {k: p[k] for k in p if k != 'text'} }")
                break
        return None
    print(f"outputs agree exactly ({label}): {len(rust)} chunks, "
          f"every field of every chunk identical")
    return rust


def main() -> int:
    if not os.path.exists(DATA):
        subprocess.run([sys.executable, os.path.join(HERE, "gen_data.py"), DATA],
                       check=True)
    if not os.path.exists(RUST_BIN):
        print(f"release binary not found at {RUST_BIN}; run cargo build --release",
              file=sys.stderr)
        return 1
    size = os.path.getsize(DATA)
    with open(DATA, encoding="utf-8") as fh:
        corpus = fh.read()
    print(f"data: {DATA} ({size} bytes, {len(corpus)} chars)")

    # Agreement first, before any timing.
    chunks = check_agree("sentence, full corpus", DATA, ARGS)
    if chunks is None:
        return 1
    for strategy in ("fixed", "paragraph"):
        agreed = check_agree(
            f"{strategy}, full corpus", DATA,
            ["--strategy", strategy, "--chunk-size", "1000", "--overlap", "100"])
        if agreed is None:
            return 1

    # Offset reconstruction spot-check on the verified output.
    for chunk in chunks[::997]:
        assert corpus[chunk["start_char"]:chunk["end_char"]] == chunk["text"]
    print("offset reconstruction spot-check passed "
          f"(every 997th of {len(chunks)} chunks)")

    rust_cmd = [RUST_BIN, DATA] + ARGS
    py_cmd = [sys.executable, os.path.join(HERE, "baseline.py"), DATA] + ARGS
    rust_times, py_times = [], []
    for _ in range(RUNS):
        for cmd, acc in ((rust_cmd, rust_times), (py_cmd, py_times)):
            start = time.perf_counter()
            run(cmd)
            acc.append(time.perf_counter() - start)

    rust_med = statistics.median(rust_times)
    py_med = statistics.median(py_times)
    print(f"\nruns (wall seconds): rust={['%.3f' % t for t in rust_times]} "
          f"python={['%.3f' % t for t in py_times]}")
    print(f"\n{'implementation':<28} {'median s':>10} {'MB/sec':>8} {'chunks/sec':>12}")
    for label, med in [("Rust (text-chunker)", rust_med),
                       ("Python (baseline.py)", py_med)]:
        print(f"{label:<28} {med:>10.3f} {size / med / 1e6:>8.1f} "
              f"{len(chunks) / med:>12,.0f}")
    print(f"\nspeedup: {py_med / rust_med:.2f}x")

    char_lens = [c["char_len"] for c in chunks]
    print("\nsample of verified output:")
    print(f"  chunks={len(chunks)} mean char_len={statistics.mean(char_lens):.1f} "
          f"min={min(char_lens)} max={max(char_lens)}")
    print(f"  approx_tokens total={sum(c['approx_tokens'] for c in chunks):,}")
    print(f"  first chunk chars {chunks[0]['start_char']}..{chunks[0]['end_char']}, "
          f"last {chunks[-1]['start_char']}..{chunks[-1]['end_char']} "
          f"of {len(corpus)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
