#!/usr/bin/env python3
"""Benchmark glob-match (Rust, release) against the Python fnmatch baseline.

Generates the seeded corpus (1M path-like lines) into /tmp if needed.
For each benchmark pattern, first verifies byte-identical matched-line
output AND identical --count output between Rust and Python; only
then times --count mode 3 times each, interleaved, and reports median
wall time, matches/sec (lines scanned per second), and speedup per
pattern plus overall. Peak RSS is measured for one pattern via child
ru_maxrss in a separate untimed run. Exits non-zero if any pattern's
output disagrees — no timing happens on unverified output.

Prerequisite: cargo build --release
"""

import os
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
DATA = "/tmp/glob-match-bench.txt"
RUST_BIN = os.path.join(PROJECT, "target", "release", "glob-match")
BASELINE = os.path.join(HERE, "baseline.py")
PATTERNS = [
    "*.rs",
    "src/*.rs",
    "**/*.py",
    "*test*.rs",
    "crates/**/*.rs",
    "docs/*.md",
]
RUNS = 3

RSS_WRAPPER = (
    "import resource, subprocess, sys\n"
    "subprocess.run(sys.argv[1:], stdout=subprocess.DEVNULL, check=True)\n"
    "print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)\n"
)


def run_capture(cmd):
    proc = subprocess.run(cmd, capture_output=True)
    if proc.returncode not in (0, 1):
        print(f"command failed ({proc.returncode}): {' '.join(cmd)}\n"
              f"{proc.stderr.decode(errors='replace')}", file=sys.stderr)
        sys.exit(1)
    return proc.stdout


def peak_rss_mb(cmd):
    proc = subprocess.run([sys.executable, "-c", RSS_WRAPPER] + cmd,
                          capture_output=True, text=True)
    if proc.returncode != 0:
        print(f"RSS run failed: {' '.join(cmd)}\n{proc.stderr}",
              file=sys.stderr)
        sys.exit(1)
    return int(proc.stdout.strip()) / 1024.0  # KiB -> MiB on Linux


def main() -> int:
    if not os.path.exists(DATA):
        subprocess.run([sys.executable, os.path.join(HERE, "gen_data.py"), DATA],
                       check=True)
    if not os.path.exists(RUST_BIN):
        print(f"release binary not found at {RUST_BIN}; "
              "run cargo build --release", file=sys.stderr)
        return 1
    with open(DATA, "rb") as fh:
        lines = sum(1 for _ in fh)
    size = os.path.getsize(DATA)
    print(f"data: {DATA} ({size:,} bytes, {lines:,} lines)")

    # Verify identical output for every pattern before any timing.
    matches = {}
    for pattern in PATTERNS:
        rust_out = run_capture([RUST_BIN, pattern, DATA])
        py_out = run_capture([sys.executable, BASELINE, pattern, DATA])
        if rust_out != py_out:
            print(f"OUTPUT MISMATCH for pattern {pattern!r}: "
                  f"rust {len(rust_out)} bytes vs python {len(py_out)} bytes")
            return 1
        rust_count = run_capture([RUST_BIN, "-c", pattern, DATA])
        py_count = run_capture([sys.executable, BASELINE, pattern, DATA, "--count"])
        if rust_count != py_count:
            print(f"COUNT MISMATCH for pattern {pattern!r}: "
                  f"rust {rust_count!r} vs python {py_count!r}")
            return 1
        matches[pattern] = int(rust_count)
        print(f"pattern {pattern!r}: output byte-identical, "
              f"{matches[pattern]:,} matches")

    print(f"\n{'pattern':<18} {'matches':>9} {'rust s':>8} {'rust lines/s':>14} "
          f"{'python s':>9} {'python lines/s':>15} {'speedup':>8}")
    rust_total = 0.0
    py_total = 0.0
    for pattern in PATTERNS:
        rust_cmd = [RUST_BIN, "-c", pattern, DATA]
        py_cmd = [sys.executable, BASELINE, pattern, DATA, "--count"]
        rust_times, py_times = [], []
        for _ in range(RUNS):
            for cmd, acc in ((rust_cmd, rust_times), (py_cmd, py_times)):
                start = time.perf_counter()
                subprocess.run(cmd, stdout=subprocess.DEVNULL, check=True)
                acc.append(time.perf_counter() - start)
        rust_med = statistics.median(rust_times)
        py_med = statistics.median(py_times)
        rust_total += rust_med
        py_total += py_med
        print(f"{pattern:<18} {matches[pattern]:>9,} {rust_med:>8.3f} "
              f"{lines / rust_med:>14,.0f} {py_med:>9.3f} "
              f"{lines / py_med:>15,.0f} {py_med / rust_med:>7.2f}x")
        print(f"{'':<18} runs rust={['%.3f' % t for t in rust_times]} "
              f"python={['%.3f' % t for t in py_times]}")

    total_scans = lines * len(PATTERNS)
    print(f"\noverall ({len(PATTERNS)} patterns x {lines:,} lines, "
          f"sum of medians): rust {rust_total:.3f} s "
          f"({total_scans / rust_total:,.0f} lines/sec), "
          f"python {py_total:.3f} s "
          f"({total_scans / py_total:,.0f} lines/sec), "
          f"speedup {py_total / rust_total:.2f}x")

    rss_pattern = PATTERNS[0]
    rust_rss = peak_rss_mb([RUST_BIN, "-c", rss_pattern, DATA])
    py_rss = peak_rss_mb([sys.executable, BASELINE, rss_pattern, DATA, "--count"])
    print(f"peak RSS for {rss_pattern!r} (child ru_maxrss, separate "
          f"untimed run): rust={rust_rss:.1f} MB python={py_rss:.1f} MB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
