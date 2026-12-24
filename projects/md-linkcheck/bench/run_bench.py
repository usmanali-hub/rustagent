#!/usr/bin/env python3
"""Benchmark md-linkcheck (Rust, release) against the Python baseline.

Generates the seeded 2,000-file corpus if needed, verifies the two
outputs agree exactly (every broken-link line and the summary) and that
the broken count equals the planted count, then times each 5 times,
interleaved, and reports medians, ranges and speedup.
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
CORPUS = os.path.join(HERE, "corpus")
MANIFEST = os.path.join(HERE, "corpus-manifest.json")
RUST_BIN = os.path.join(PROJECT, "target", "release", "md-linkcheck")
RUNS = 5


def run(cmd):
    proc = subprocess.run(cmd, capture_output=True)
    return proc.returncode, proc.stdout.decode("utf-8", "replace")


def timed(cmd):
    start = time.perf_counter()
    code, out = run(cmd)
    return time.perf_counter() - start, code, out


def main():
    if not os.path.exists(RUST_BIN):
        print("build first: cargo build --release", file=sys.stderr)
        return 1
    if not os.path.isdir(CORPUS) or not os.path.exists(MANIFEST):
        subprocess.run([sys.executable, os.path.join(HERE, "gen_data.py")],
                       check=True, capture_output=True)
    with open(MANIFEST) as f:
        manifest = json.load(f)

    rust_cmd = [RUST_BIN, CORPUS]
    py_cmd = [sys.executable, os.path.join(HERE, "baseline.py"), CORPUS]

    rust_code, rust_out = run(rust_cmd)
    py_code, py_out = run(py_cmd)
    if rust_out != py_out or rust_code != py_code:
        print("OUTPUT MISMATCH")
        rust_lines, py_lines = rust_out.splitlines(), py_out.splitlines()
        for i, (a, b) in enumerate(zip(rust_lines, py_lines)):
            if a != b:
                print(f"first difference line {i}:\n  rust:   {a}\n  python: {b}")
                break
        print(f"rust {len(rust_lines)} lines exit {rust_code}, "
              f"python {len(py_lines)} lines exit {py_code}")
        return 1
    summary = rust_out.strip().splitlines()[-1]
    broken = int(summary.rsplit(",", 1)[1].split()[0])
    if broken != manifest["planted_total"]:
        print(f"broken count {broken} != planted {manifest['planted_total']}")
        return 1
    print(f"verified: outputs identical, exit {rust_code}, {summary} "
          f"(planted {manifest['planted_broken']})")

    rust_times, py_times = [], []
    for _ in range(RUNS):
        t, _, _ = timed(rust_cmd)
        rust_times.append(t)
        t, _, _ = timed(py_cmd)
        py_times.append(t)

    files = manifest["files"]
    for label, times in (("Rust", rust_times), ("Python", py_times)):
        med = statistics.median(times)
        print(f"{label}: median {med:.3f} s  range {min(times):.3f}-{max(times):.3f} s  "
              f"{files / med:,.0f} files/sec  runs "
              + " / ".join(f"{t:.3f}" for t in times))
    print(f"speedup: {statistics.median(py_times) / statistics.median(rust_times):.2f}x")
    return 0


if __name__ == "__main__":
    sys.exit(main())
