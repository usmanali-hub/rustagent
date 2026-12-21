#!/usr/bin/env python3
"""Benchmark csv-profiler (Rust, release) against the Python baseline.

Generates the seeded 200k-row file if needed, runs each implementation
3 times with --json, reports the median wall time and rows/sec, and
verifies the two JSON outputs agree (counts, types, distinct and top-5
exact; floats within 1e-6 relative). Exits non-zero if they disagree.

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
DATA = "/tmp/csv-profiler-bench.csv"
RUST_BIN = os.path.join(PROJECT, "target", "release", "csv-profiler")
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
    for key in ["rows", "blank_lines", "ragged_short", "ragged_long"]:
        if rust[key] != py[key]:
            problems.append(f"{key}: rust={rust[key]} python={py[key]}")
    if len(rust["columns"]) != len(py["columns"]):
        problems.append("column count differs")
        return problems
    for rc, pc in zip(rust["columns"], py["columns"]):
        name = rc["name"]
        for key in ["name", "rows", "empty", "type", "distinct", "min_len", "max_len"]:
            if rc[key] != pc[key]:
                problems.append(f"{name}.{key}: rust={rc[key]} python={pc[key]}")
        if not close(rc["empty_rate"], pc["empty_rate"]):
            problems.append(f"{name}.empty_rate: rust={rc['empty_rate']} python={pc['empty_rate']}")
        rn, pn = rc["numeric"], pc["numeric"]
        if (rn is None) != (pn is None):
            problems.append(f"{name}.numeric presence differs")
        elif rn is not None:
            if rn["count"] != pn["count"]:
                problems.append(f"{name}.numeric.count: rust={rn['count']} python={pn['count']}")
            for key in ["min", "max", "mean"]:
                if not close(rn[key], pn[key]):
                    problems.append(f"{name}.numeric.{key}: rust={rn[key]} python={pn[key]}")
        if rc["top"] != pc["top"]:
            problems.append(f"{name}.top: rust={rc['top']} python={pc['top']}")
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
    print(f"data: {DATA} ({size} bytes)")

    rust_med, rust_times, rust_out = timed([RUST_BIN, DATA, "--json"])
    py_med, py_times, py_out = timed(
        [sys.executable, os.path.join(HERE, "baseline.py"), DATA, "--json"])

    problems = check_agree(rust_out, py_out)
    if problems:
        print("OUTPUT MISMATCH between Rust and Python:")
        for p in problems:
            print(f"  {p}")
        return 1
    print("outputs agree: counts/types/distinct/top-5 exact, floats within 1e-6 relative")

    rows = rust_out["rows"]
    print(f"\nruns (wall seconds): rust={['%.3f' % t for t in rust_times]} "
          f"python={['%.3f' % t for t in py_times]}")
    print(f"\n{'implementation':<28} {'median s':>10} {'rows/sec':>12} {'MB/sec':>8}")
    for label, med in [("Rust (csv-profiler)", rust_med), ("Python (baseline.py)", py_med)]:
        print(f"{label:<28} {med:>10.3f} {rows / med:>12,.0f} {size / med / 1e6:>8.1f}")
    print(f"\nspeedup: {py_med / rust_med:.2f}x")

    print("\nsample of verified output:")
    for c in rust_out["columns"]:
        num = ""
        if c["numeric"]:
            n = c["numeric"]
            num = f" min={n['min']} max={n['max']} mean={n['mean']:.4f}"
        print(f"  {c['name']:<8} {c['type']:<8} empty={c['empty']:<7} "
              f"distinct={c['distinct']:<7}{num}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
