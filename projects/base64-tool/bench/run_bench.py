#!/usr/bin/env python3
"""Benchmark base64-tool (Rust, release) against the Python `base64`
baseline and, when available, coreutils `base64`.

Verification before any timing:
  1. Assorted generated files (0 B to 1 MiB, including every length
     mod 3 and the 57/114-byte line-wrap boundaries) encoded by the
     Rust binary must be byte-identical to Python's oracle
     (`encodebytes` wrapped, `b64encode` no-wrap, `urlsafe_b64encode`)
     and to coreutils; Python-encoded data must decode back exactly.
  2. On the 64 MiB benchmark file: wrapped encode output must be
     byte-identical across Rust, Python and coreutils; no-wrap encode
     likewise; decoding the wrapped file must reproduce the original
     bytes exactly in all three.

Then each implementation is timed 5 times, interleaved, stdout to
/dev/null, after one untimed warm-up run each (page cache). Three
operations: encode wrapped (the CLI default), encode no-wrap (codec
only — Python's wrapped encoder has a Python-level line loop, see
baseline.py), and decode of the wrapped file. Throughput is input
bytes per second. Peak RSS is measured per implementation with a
wrapper process reporting its child's ru_maxrss. Medians reported.
Exits non-zero on any mismatch.

Prerequisite: cargo build --release
"""

import base64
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
DATA = "/tmp/base64-tool-bench.bin"
ENCODED = "/tmp/base64-tool-bench.b64"
RUST_BIN = os.path.join(PROJECT, "target", "release", "base64-tool")
BASELINE = os.path.join(HERE, "baseline.py")
RUNS = 5

# Wrapper that runs a command with stdout to /dev/null and prints the
# child's peak RSS (ru_maxrss, KiB on Linux) to its own stdout.
RSS_WRAPPER = """
import resource, subprocess, sys
subprocess.run(sys.argv[1:], stdout=subprocess.DEVNULL, check=True)
print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)
"""


def run_capture(cmd, data=None):
    proc = subprocess.run(cmd, input=data, capture_output=True)
    if proc.returncode != 0:
        print(f"command failed: {' '.join(cmd)}\n"
              f"{proc.stderr.decode(errors='replace')}", file=sys.stderr)
        sys.exit(1)
    return proc.stdout


def hash_stdout(cmd):
    """SHA-256 of a command's stdout, streamed (outputs are ~85 MiB)."""
    h = hashlib.sha256()
    with subprocess.Popen(cmd, stdout=subprocess.PIPE) as proc:
        while True:
            chunk = proc.stdout.read(1024 * 1024)
            if not chunk:
                break
            h.update(chunk)
        if proc.wait() != 0:
            print(f"command failed: {' '.join(cmd)}", file=sys.stderr)
            sys.exit(1)
    return h.hexdigest()


def verify_small_files(coreutils):
    rng = random.Random(1234)
    sizes = [0, 1, 2, 3, 4, 5, 56, 57, 58, 59, 113, 114, 115,
             1000, 65536, 1024 * 1024]
    for size in sizes:
        data = rng.randbytes(size)
        checks = [
            ([RUST_BIN], base64.encodebytes(data)),
            ([RUST_BIN, "--no-wrap"], base64.b64encode(data)),
            ([RUST_BIN, "--url-safe", "--no-wrap"],
             base64.urlsafe_b64encode(data)),
        ]
        if coreutils:
            checks.append(([coreutils], base64.encodebytes(data)))
            checks.append(([coreutils, "-w", "0"], base64.b64encode(data)))
        for cmd, expected in checks:
            out = run_capture(cmd, data)
            if out != expected:
                print(f"MISMATCH size {size} cmd {cmd}: "
                      f"output differs from Python oracle")
                return False
        for args, encoded in [
            ([RUST_BIN, "-d"], base64.encodebytes(data)),
            ([RUST_BIN, "-d", "--url-safe"], base64.urlsafe_b64encode(data)),
        ]:
            if run_capture(args, encoded) != data:
                print(f"MISMATCH decode size {size} cmd {args}")
                return False
    print(f"small inputs: {len(sizes)} sizes (0 B..1 MiB, all length "
          f"mod 3, wrap boundaries) byte-identical to Python oracle"
          f"{' and coreutils' if coreutils else ''}; decode roundtrips exact")
    return True


def peak_rss_mb(cmd):
    out = run_capture([sys.executable, "-c", RSS_WRAPPER] + cmd)
    return int(out.strip()) / 1024.0


def time_impls(label, impls, input_bytes):
    """Warm up, then time each impl RUNS times interleaved. Returns
    {label: median seconds} and prints the table."""
    for _, cmd in impls:
        subprocess.run(cmd, stdout=subprocess.DEVNULL, check=True)
    times = {name: [] for name, _ in impls}
    for _ in range(RUNS):
        for name, cmd in impls:
            start = time.perf_counter()
            subprocess.run(cmd, stdout=subprocess.DEVNULL, check=True)
            times[name].append(time.perf_counter() - start)
    print(f"\n{label} (input {input_bytes} bytes)")
    print(f"  runs (wall seconds):")
    for name, _ in impls:
        print(f"    {name:<28} {['%.3f' % t for t in times[name]]}")
    medians = {}
    for name, _ in impls:
        med = statistics.median(times[name])
        medians[name] = med
        print(f"  {name:<28} median {med:>7.3f} s  "
              f"{input_bytes / med / 1e6:>8.1f} MB/sec  "
              f"{input_bytes / med / 1024**2:>8.1f} MiB/sec")
    rust_med = medians[impls[0][0]]
    for name, _ in impls[1:]:
        ratio = medians[name] / rust_med
        if ratio >= 1:
            print(f"  Rust is {ratio:.2f}x the speed of {name}")
        else:
            print(f"  {name} is {1 / ratio:.2f}x the speed of Rust")
    return medians


def main() -> int:
    if not os.path.exists(RUST_BIN):
        print(f"release binary not found at {RUST_BIN}; run cargo build --release",
              file=sys.stderr)
        return 1
    if not os.path.exists(DATA):
        print(f"generating {DATA} (64 MiB, seed 42) ...")
        subprocess.run([sys.executable, os.path.join(HERE, "gen_data.py"), DATA],
                       check=True)
    size = os.path.getsize(DATA)
    coreutils = shutil.which("base64")
    print(f"data: {DATA} ({size} bytes = {size / 1024**2:.0f} MiB)")

    if not verify_small_files(coreutils):
        return 1

    # Wrapped encoded form of the benchmark file, for decode timing.
    with open(ENCODED, "wb") as f:
        subprocess.run([RUST_BIN, DATA], stdout=f, check=True)
    encoded_size = os.path.getsize(ENCODED)
    print(f"encoded: {ENCODED} ({encoded_size} bytes)")

    # Byte-identity on the benchmark file itself, before timing.
    encode_impls = [
        ("Rust (base64-tool)", [RUST_BIN, DATA]),
        ("Python (base64.encodebytes)",
         [sys.executable, BASELINE, "encode", DATA]),
    ]
    nowrap_impls = [
        ("Rust (base64-tool --no-wrap)", [RUST_BIN, "--no-wrap", DATA]),
        ("Python (base64.b64encode)",
         [sys.executable, BASELINE, "encode-nowrap", DATA]),
    ]
    decode_impls = [
        ("Rust (base64-tool -d)", [RUST_BIN, "-d", ENCODED]),
        ("Python (base64.b64decode)",
         [sys.executable, BASELINE, "decode", ENCODED]),
    ]
    if coreutils:
        encode_impls.append(("coreutils base64", [coreutils, DATA]))
        nowrap_impls.append(("coreutils base64 -w 0", [coreutils, "-w", "0", DATA]))
        decode_impls.append(("coreutils base64 -d", [coreutils, "-d", ENCODED]))

    for label, impls in [("encode wrapped", encode_impls),
                         ("encode no-wrap", nowrap_impls)]:
        hashes = {name: hash_stdout(cmd) for name, cmd in impls}
        if len(set(hashes.values())) != 1:
            print(f"OUTPUT MISMATCH ({label}): {hashes}")
            return 1
        print(f"{label}: byte-identical output from all {len(impls)} "
              f"implementations (sha256 {next(iter(hashes.values()))[:16]}...)")

    with open(DATA, "rb") as f:
        original_hash = hashlib.sha256(f.read()).hexdigest()
    for name, cmd in decode_impls:
        if hash_stdout(cmd) != original_hash:
            print(f"DECODE MISMATCH: {name} does not reproduce the original")
            return 1
    print(f"decode: all {len(decode_impls)} implementations reproduce "
          f"the original 64 MiB exactly")

    time_impls("encode, wrapped at 76 (CLI default)", encode_impls, size)
    time_impls("encode, no wrap (codec only)", nowrap_impls, size)
    time_impls("decode, wrapped input", decode_impls, encoded_size)

    print("\npeak RSS (one run each, stdout to /dev/null):")
    for label, impls in [("encode wrapped", encode_impls),
                         ("decode wrapped", decode_impls)]:
        for name, cmd in impls:
            print(f"  {label:<16} {name:<32} {peak_rss_mb(cmd):.1f} MB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
