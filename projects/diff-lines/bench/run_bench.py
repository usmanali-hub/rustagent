#!/usr/bin/env python3
"""Benchmark diff-lines (Rust, release) against the Python difflib
baseline on a 50,000-line file pair with scattered edits.

The two outputs are not expected to be byte-identical (different
algorithms, different hunk choices), so before any timing both are
verified the same way the oracle verifies against GNU diff: applying
each unified diff to file A must reconstruct file B exactly. Edit
counts and output sizes are reported for both, since a faster diff
that emits a much larger script would not be an equivalent result.
Then each side is timed 3 times, interleaved, medians reported; peak
RSS comes from child ru_maxrss in a separate untimed run. The corpus
is regenerated deterministically (seed 42) into /tmp, never the repo.

Prerequisite: cargo build --release
"""

import os
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
sys.path.insert(0, HERE)
from oracle_check import apply_unified  # noqa: E402

FILE_A = "/tmp/diff-lines-bench-a.txt"
FILE_B = "/tmp/diff-lines-bench-b.txt"
RUST_BIN = os.path.join(PROJECT, "target", "release", "diff-lines")
BASELINE = os.path.join(HERE, "baseline.py")
RUNS = 3

RSS_WRAPPER = (
    "import resource, subprocess, sys\n"
    "proc = subprocess.run(sys.argv[1:], stdout=subprocess.DEVNULL)\n"
    "assert proc.returncode in (0, 1), proc.returncode\n"
    "print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)\n"
)


def peak_rss_mb(cmd):
    proc = subprocess.run([sys.executable, "-c", RSS_WRAPPER] + cmd,
                          capture_output=True, text=True)
    if proc.returncode != 0:
        print(f"RSS run failed: {' '.join(cmd)}\n{proc.stderr}",
              file=sys.stderr)
        sys.exit(1)
    return int(proc.stdout.strip()) / 1024.0  # KiB -> MiB on Linux


def main() -> int:
    if not os.path.exists(RUST_BIN):
        print(f"release binary not found at {RUST_BIN}; "
              "run cargo build --release", file=sys.stderr)
        return 1
    subprocess.run([sys.executable, os.path.join(HERE, "gen_data.py")],
                   check=True)
    with open(FILE_A, "rb") as fh:
        a_data = fh.read()
    with open(FILE_B, "rb") as fh:
        b_data = fh.read()
    a_lines = a_data.count(b"\n")
    print(f"data: A {len(a_data):,} bytes / {a_lines:,} lines, "
          f"B {len(b_data):,} bytes / {b_data.count(bytes([10])):,} lines")

    rust_cmd = [RUST_BIN, FILE_A, FILE_B]
    py_cmd = [sys.executable, BASELINE, FILE_A, FILE_B]

    # Verify both outputs reconstruct B before timing anything.
    for name, cmd in (("rust", rust_cmd), ("python difflib", py_cmd)):
        proc = subprocess.run(cmd, capture_output=True)
        if proc.returncode != 1:
            print(f"{name}: exit {proc.returncode}, expected 1 (differ)")
            return 1
        try:
            rebuilt, edits = apply_unified(a_data, proc.stdout)
        except ValueError as exc:
            print(f"{name}: output unapplyable: {exc}")
            return 1
        if rebuilt != b_data:
            print(f"{name}: output does not reconstruct B")
            return 1
        hunks = proc.stdout.count(b"\n@@ ") + proc.stdout.startswith(b"@@ ")
        print(f"{name}: verified reconstructs B; {edits:,} edit lines, "
              f"{hunks:,} hunks, {len(proc.stdout):,} output bytes")

    rust_times, py_times = [], []
    for _ in range(RUNS):
        for cmd, acc in ((rust_cmd, rust_times), (py_cmd, py_times)):
            start = time.perf_counter()
            proc = subprocess.run(cmd, stdout=subprocess.DEVNULL)
            acc.append(time.perf_counter() - start)
            assert proc.returncode == 1
    rust_med = statistics.median(rust_times)
    py_med = statistics.median(py_times)
    print(f"\nrust:   median {rust_med:.3f} s "
          f"({a_lines / rust_med:,.0f} lines/sec) "
          f"runs {['%.3f' % t for t in rust_times]}")
    print(f"python: median {py_med:.3f} s "
          f"({a_lines / py_med:,.0f} lines/sec) "
          f"runs {['%.3f' % t for t in py_times]}")
    print(f"speedup: {py_med / rust_med:.2f}x")

    rust_rss = peak_rss_mb(rust_cmd)
    py_rss = peak_rss_mb(py_cmd)
    print(f"peak RSS (child ru_maxrss, separate untimed run): "
          f"rust={rust_rss:.1f} MB python={py_rss:.1f} MB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
