#!/usr/bin/env python3
"""Benchmark log-stats (Rust, release) against the Python baseline.

Generates the seeded 200k-line log if needed, verifies the two JSON
outputs agree (counts, status classes, bytes, top paths, methods and
histogram percentiles exact; float means/rates within 1e-9 relative),
then times each implementation 5 times with --json, interleaved,
and reports median wall time, lines/sec, and speedup with ranges.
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
DATA = "/tmp/log-stats-bench.log"
RUST_BIN = os.path.join(PROJECT, "target", "release", "log-stats")
RUNS = 5


def run(cmd):
    proc = subprocess.run(cmd, capture_output=True, text=True)
    if proc.returncode != 0:
        print(f"command failed: {' '.join(cmd)}\n{proc.stderr}", file=sys.stderr)
        sys.exit(1)
    return proc.stdout


def close(a, b):
    if a is None or b is None:
        return a is b
    return abs(a - b) <= 1e-9 * max(1.0, abs(a), abs(b))


def check_agree(rust, py):
    problems = []
    for key in ["total_lines", "requests", "malformed", "bytes_total",
                "status_classes", "methods", "top_paths"]:
        if rust[key] != py[key]:
            problems.append(f"{key}: rust={rust[key]} python={py[key]}")
    for key in ["error_rate", "client_error_rate"]:
        if not close(rust[key], py[key]):
            problems.append(f"{key}: rust={rust[key]} python={py[key]}")
    rl, pl = rust["latency_ms"], py["latency_ms"]
    for key in ["count", "p50", "p95", "p99"]:
        if rl[key] != pl[key]:
            problems.append(f"latency_ms.{key}: rust={rl[key]} python={pl[key]}")
    for key in ["mean", "min", "max"]:
        if not close(rl[key], pl[key]):
            problems.append(f"latency_ms.{key}: rust={rl[key]} python={pl[key]}")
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
    rust_cmd = [RUST_BIN, DATA, "--json"]
    py_cmd = [sys.executable, os.path.join(HERE, "baseline.py"), DATA, "--json"]
    print(f"data: {DATA} ({size} bytes)")

    # Agreement first, before any timing.
    rust_out = json.loads(run(rust_cmd))
    py_out = json.loads(run(py_cmd))
    problems = check_agree(rust_out, py_out)
    if problems:
        print("OUTPUT MISMATCH between Rust and Python:")
        for p in problems:
            print(f"  {p}")
        return 1
    print("outputs agree: counts/status/bytes/top-paths/methods/percentiles "
          "exact, float means/rates within 1e-9 relative")

    rust_times, py_times = [], []
    for _ in range(RUNS):
        for cmd, acc in ((rust_cmd, rust_times), (py_cmd, py_times)):
            start = time.perf_counter()
            run(cmd)
            acc.append(time.perf_counter() - start)

    rust_med = statistics.median(rust_times)
    py_med = statistics.median(py_times)
    lines = rust_out["total_lines"]
    print(f"\nruns (wall seconds): rust={['%.3f' % t for t in rust_times]} "
          f"python={['%.3f' % t for t in py_times]}")
    print(f"\n{'implementation':<28} {'median s':>10} {'lines/sec':>12} {'MB/sec':>8}")
    for label, med in [("Rust (log-stats)", rust_med), ("Python (baseline.py)", py_med)]:
        print(f"{label:<28} {med:>10.3f} {lines / med:>12,.0f} {size / med / 1e6:>8.1f}")
    print(f"\nspeedup: {py_med / rust_med:.2f}x")

    print("\nsample of verified output:")
    print(f"  lines={rust_out['total_lines']} requests={rust_out['requests']} "
          f"malformed={rust_out['malformed']} status={rust_out['status_classes']}")
    print(f"  error_rate={rust_out['error_rate']:.4f} "
          f"bytes_total={rust_out['bytes_total']}")
    lat = rust_out["latency_ms"]
    print(f"  latency ms: mean={lat['mean']:.2f} p50={lat['p50']:.0f} "
          f"p95={lat['p95']:.0f} p99={lat['p99']:.0f} max={lat['max']:.1f}")
    for entry in rust_out["top_paths"][:5]:
        print(f"  top: {entry['count']:>8}  {entry['path']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
