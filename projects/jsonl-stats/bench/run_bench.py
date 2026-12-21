#!/usr/bin/env python3
"""Benchmark jsonl-stats (Rust, release) against the Python baseline.

Generates the seeded 200k-line file if needed, runs each implementation
3 times on identical arguments, reports the median wall time and
lines/sec, and verifies the two JSON outputs agree (counts exact,
floats within 1e-6 relative). Exits non-zero if they disagree.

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
DATA = "/tmp/jsonl-stats-bench.jsonl"
RUST_BIN = os.path.join(PROJECT, "target", "release", "jsonl-stats")
ARGS = [
    "--field", "latency_ms",
    "--field", "bytes",
    "--field", "user.id",
    "--top", "service",
    "--top", "user.tier",
    "--json",
]
RUNS = 3


def timed(cmd):
    times = []
    out = None
    for _ in range(RUNS):
        start = time.perf_counter()
        proc = subprocess.run(cmd, capture_output=True, text=True)
        times.append(time.perf_counter() - start)
        if proc.returncode != 0:
            print(f"command failed: {' '.join(cmd)}\n{proc.stderr}", file=sys.stderr)
            sys.exit(1)
        out = proc.stdout
    return statistics.median(times), times, json.loads(out)


def close(a, b):
    if a is None or b is None:
        return a is b
    return abs(a - b) <= 1e-6 * max(1.0, abs(a), abs(b))


def check_agree(rust, py):
    problems = []
    for key in ["total_lines", "blank_lines", "malformed_lines", "records",
                "filtered_out", "matched"]:
        if rust[key] != py[key]:
            problems.append(f"{key}: rust={rust[key]} python={py[key]}")
    for rf, pf in zip(rust["fields"], py["fields"]):
        for key in ["count", "missing", "non_numeric"]:
            if rf[key] != pf[key]:
                problems.append(f"{rf['field']}.{key}: rust={rf[key]} python={pf[key]}")
        for key in ["min", "max", "sum", "mean", "p50", "p95", "p99"]:
            if not close(rf[key], pf[key]):
                problems.append(f"{rf['field']}.{key}: rust={rf[key]} python={pf[key]}")
    for rt, pt in zip(rust["tops"], py["tops"]):
        if rt != pt:
            problems.append(f"top {rt['field']}: rust={rt} python={pt}")
    return problems


def main() -> int:
    if not os.path.exists(DATA):
        subprocess.run([sys.executable, os.path.join(HERE, "gen_data.py"), DATA],
                       check=True)
    if not os.path.exists(RUST_BIN):
        print(f"release binary not found at {RUST_BIN}; run cargo build --release",
              file=sys.stderr)
        return 1
    size = os.path.getsize(DATA)
    with open(DATA, "rb") as fh:
        lines = sum(1 for _ in fh)
    print(f"data: {DATA} ({lines} lines, {size} bytes)")
    print(f"args: {' '.join(ARGS)}")

    rust_med, rust_times, rust_out = timed([RUST_BIN, DATA] + ARGS)
    py_med, py_times, py_out = timed(
        [sys.executable, os.path.join(HERE, "baseline.py"), DATA] + ARGS)

    problems = check_agree(rust_out, py_out)
    if problems:
        print("OUTPUT MISMATCH between Rust and Python:")
        for p in problems:
            print(f"  {p}")
        return 1
    print("outputs agree: counts exact, floats within 1e-6 relative")

    print(f"\nruns (wall seconds): rust={['%.3f' % t for t in rust_times]} "
          f"python={['%.3f' % t for t in py_times]}")
    print(f"{'implementation':<16} {'median s':>10} {'lines/sec':>14} {'MB/sec':>10}")
    for name, med in [("rust", rust_med), ("python", py_med)]:
        print(f"{name:<16} {med:>10.3f} {lines / med:>14,.0f} {size / med / 1e6:>10.1f}")
    print(f"speedup: {py_med / rust_med:.2f}x")
    print("\nsummary json:")
    print(json.dumps({
        "lines": lines,
        "bytes": size,
        "rust_median_s": round(rust_med, 3),
        "python_median_s": round(py_med, 3),
        "rust_lines_per_sec": round(lines / rust_med),
        "python_lines_per_sec": round(lines / py_med),
        "speedup": round(py_med / rust_med, 2),
        "malformed_lines": rust_out["malformed_lines"],
        "latency_ms": rust_out["fields"][0],
        "top_service": rust_out["tops"][0]["top"][:3],
    }, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
