#!/usr/bin/env python3
"""Benchmark sha256-tool (Rust, release) against Python hashlib and,
when available, coreutils sha256sum.

Verification before any timing:
  1. Assorted generated files (0 B to 1 MiB, including every padding
     boundary) hashed by the Rust binary, Python hashlib, and
     sha256sum must agree exactly.
  2. The 256 MiB benchmark file must give byte-identical output from
     all three.

Then each implementation is timed 5 times, interleaved, stdout to
/dev/null, after one untimed warm-up run each (page cache). Medians
and MB/sec are reported. Exits non-zero on any mismatch.

Prerequisite: cargo build --release
"""

import hashlib
import os
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
DATA = "/tmp/sha256-tool-bench.bin"
RUST_BIN = os.path.join(PROJECT, "target", "release", "sha256-tool")
RUNS = 5


def run_capture(cmd):
    proc = subprocess.run(cmd, capture_output=True)
    if proc.returncode != 0:
        print(f"command failed: {' '.join(cmd)}\n"
              f"{proc.stderr.decode(errors='replace')}", file=sys.stderr)
        sys.exit(1)
    return proc.stdout.decode()


def verify_small_files(sha256sum):
    rng = random.Random(1234)
    sizes = [0, 1, 55, 56, 57, 63, 64, 65, 119, 120, 127, 128, 129,
             1000, 65536, 1024 * 1024]
    with tempfile.TemporaryDirectory() as tmp:
        for size in sizes:
            data = rng.randbytes(size)
            path = os.path.join(tmp, f"f{size}.bin")
            with open(path, "wb") as f:
                f.write(data)
            expected = hashlib.sha256(data).hexdigest()
            rust = run_capture([RUST_BIN, path]).split()[0]
            if rust != expected:
                print(f"MISMATCH size {size}: rust {rust} != hashlib {expected}")
                return False
            if sha256sum:
                core = run_capture([sha256sum, path]).split()[0]
                if core != expected:
                    print(f"MISMATCH size {size}: sha256sum {core} != {expected}")
                    return False
    print(f"small files: {len(sizes)} sizes (0 B..1 MiB, all padding "
          f"boundaries) agree across rust/hashlib"
          f"{'/sha256sum' if sha256sum else ''}")
    return True


def main() -> int:
    if not os.path.exists(RUST_BIN):
        print(f"release binary not found at {RUST_BIN}; run cargo build --release",
              file=sys.stderr)
        return 1
    if not os.path.exists(DATA):
        print(f"generating {DATA} (256 MiB, seed 42) ...")
        subprocess.run([sys.executable, os.path.join(HERE, "gen_data.py"), DATA],
                       check=True)
    size = os.path.getsize(DATA)
    sha256sum = shutil.which("sha256sum")
    print(f"data: {DATA} ({size} bytes = {size / 1024**2:.0f} MiB)")

    if not verify_small_files(sha256sum):
        return 1

    impls = [
        ("Rust (sha256-tool)", [RUST_BIN, DATA]),
        ("Python (hashlib/OpenSSL)", [sys.executable,
                                      os.path.join(HERE, "baseline.py"), DATA]),
    ]
    if sha256sum:
        impls.append(("coreutils sha256sum", [sha256sum, DATA]))

    outputs = {label: run_capture(cmd) for label, cmd in impls}
    reference = outputs[impls[0][0]]
    for label, out in outputs.items():
        if out != reference:
            print(f"OUTPUT MISMATCH: {label}: {out!r} != {reference!r}")
            return 1
    print(f"benchmark file: byte-identical output from all "
          f"{len(impls)} implementations")
    print(f"digest: {reference.split()[0]}")

    # One warm-up each so every timed run reads from page cache.
    for _, cmd in impls:
        subprocess.run(cmd, stdout=subprocess.DEVNULL, check=True)

    times = {label: [] for label, _ in impls}
    for _ in range(RUNS):
        for label, cmd in impls:
            start = time.perf_counter()
            subprocess.run(cmd, stdout=subprocess.DEVNULL, check=True)
            times[label].append(time.perf_counter() - start)

    print(f"\nruns (wall seconds):")
    for label, _ in impls:
        print(f"  {label:<28} {['%.3f' % t for t in times[label]]}")
    print(f"\n{'implementation':<28} {'median s':>10} {'MB/sec':>10} {'MiB/sec':>10}")
    medians = {}
    for label, _ in impls:
        med = statistics.median(times[label])
        medians[label] = med
        print(f"{label:<28} {med:>10.3f} {size / med / 1e6:>10.1f} "
              f"{size / med / 1024**2:>10.1f}")

    rust_med = medians[impls[0][0]]
    for label, _ in impls[1:]:
        ratio = medians[label] / rust_med
        if ratio >= 1:
            print(f"\nRust is {ratio:.2f}x the speed of {label}")
        else:
            print(f"\n{label} is {1 / ratio:.2f}x the speed of Rust")
    return 0


if __name__ == "__main__":
    sys.exit(main())
