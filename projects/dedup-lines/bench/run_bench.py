#!/usr/bin/env python3
"""Benchmark dedup-lines (Rust, release) against the Python baseline.

Generates the seeded 500k-line corpus if needed, verifies byte-identical
stdout and stderr in four modes (default, --count, --ignore-case --trim,
all three), then times default mode 5 times each, interleaved, stdout to
/dev/null, and reports median wall time, lines/sec, and speedup.
Exits non-zero if any mode's output disagrees.

Prerequisite: cargo build --release
"""

import os
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
DATA = "/tmp/dedup-lines-bench.txt"
RUST_BIN = os.path.join(PROJECT, "target", "release", "dedup-lines")
RUNS = 5
MODES = [[], ["--count"], ["--ignore-case", "--trim"],
         ["--count", "--ignore-case", "--trim"]]


def run_capture(cmd):
    proc = subprocess.run(cmd, capture_output=True)
    if proc.returncode != 0:
        print(f"command failed: {' '.join(cmd)}\n{proc.stderr.decode(errors='replace')}",
              file=sys.stderr)
        sys.exit(1)
    return proc.stdout, proc.stderr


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

    # Byte-identical output in every mode, before any timing.
    stats_line = None
    for mode in MODES:
        rust_out, rust_err = run_capture([RUST_BIN, DATA] + mode)
        py_out, py_err = run_capture(
            [sys.executable, os.path.join(HERE, "baseline.py"), DATA] + mode)
        if rust_out != py_out or rust_err != py_err:
            print(f"OUTPUT MISMATCH in mode {mode or ['(default)']}: "
                  f"stdout {len(rust_out)} vs {len(py_out)} bytes, "
                  f"stderr {rust_err!r} vs {py_err!r}")
            return 1
        if not mode:
            stats_line = rust_err.decode().strip()
        print(f"mode {' '.join(mode) or '(default)'}: stdout+stderr byte-identical "
              f"({len(rust_out)} bytes out)")
    print(f"stats: {stats_line}")
    lines = int(stats_line.split()[2])

    rust_cmd = [RUST_BIN, DATA, "--quiet"]
    py_cmd = [sys.executable, os.path.join(HERE, "baseline.py"), DATA, "--quiet"]
    rust_times, py_times = [], []
    for _ in range(RUNS):
        for cmd, acc in ((rust_cmd, rust_times), (py_cmd, py_times)):
            start = time.perf_counter()
            subprocess.run(cmd, stdout=subprocess.DEVNULL, check=True)
            acc.append(time.perf_counter() - start)

    rust_med = statistics.median(rust_times)
    py_med = statistics.median(py_times)
    print(f"\nruns (wall seconds): rust={['%.3f' % t for t in rust_times]} "
          f"python={['%.3f' % t for t in py_times]}")
    print(f"\n{'implementation':<28} {'median s':>10} {'lines/sec':>12} {'MB/sec':>8}")
    for label, med in [("Rust (dedup-lines)", rust_med),
                       ("Python (baseline.py)", py_med)]:
        print(f"{label:<28} {med:>10.3f} {lines / med:>12,.0f} {size / med / 1e6:>8.1f}")
    print(f"\nspeedup: {py_med / rust_med:.2f}x")
    return 0


if __name__ == "__main__":
    sys.exit(main())
