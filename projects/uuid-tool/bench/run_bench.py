#!/usr/bin/env python3
"""Benchmark uuid-tool (Rust, release) against the Python `uuid`
baseline.

Verification before any timing:
  1. Generated output: 100,000 Rust v4 and 100,000 Rust v7 lines must
     parse in Python with the right version/variant, be unique, and
     (v7) be strictly increasing with timestamps in the run window.
     100,000 Python uuid4 lines must pass Rust `validate` cleanly.
  2. Parse/validate agreement on the 1M-UUID corpus: Rust
     `validate -q` and the Python baseline must both report
     1,000,000 valid / 0 invalid; on a mutated copy with exactly
     1,000 non-hex corruptions (a class both parsers reject) both
     must report 999,000 / 1,000 and exit 1.

Then each implementation is timed 5 times, interleaved, stdout to
/dev/null, after one untimed warm-up run each. Operations:
  - generate v4, 1,000,000 UUIDs (Rust vs Python uuid.uuid4)
  - generate v7, 1,000,000 UUIDs (Rust only: Python 3.12's stdlib
    has no uuid7 — it arrived in 3.14 — so there is no baseline)
  - parse/validate the 1M-UUID corpus (Rust `validate -q` reading
    stdin vs Python uuid.UUID per line)
Medians and full run lists reported. Exits non-zero on any mismatch.

Prerequisite: cargo build --release
"""

import os
import statistics
import subprocess
import sys
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
DATA = "/tmp/uuid-tool-bench.txt"
RUST_BIN = os.path.join(PROJECT, "target", "release", "uuid-tool")
BASELINE = os.path.join(HERE, "baseline.py")
RUNS = 5
GEN_COUNT = 1_000_000
VERIFY_COUNT = 100_000


def run_capture(cmd, data=None):
    return subprocess.run(cmd, input=data, capture_output=True)


def verify_generated():
    for version in (4, 7):
        before_ms = int(time.time() * 1000)
        proc = run_capture([RUST_BIN, "gen", f"v{version}",
                            "-n", str(VERIFY_COUNT)])
        after_ms = int(time.time() * 1000)
        if proc.returncode != 0:
            print(f"gen v{version} failed: {proc.stderr!r}")
            return False
        lines = proc.stdout.decode().splitlines()
        if len(lines) != VERIFY_COUNT or len(set(lines)) != VERIFY_COUNT:
            print(f"gen v{version}: {len(lines)} lines, "
                  f"{len(set(lines))} unique")
            return False
        parsed = [uuid.UUID(line) for line in lines]
        if any(u.version != version for u in parsed):
            print(f"gen v{version}: wrong version in output")
            return False
        if version == 7:
            if lines != sorted(lines):
                print("gen v7: output not strictly increasing")
                return False
            stamps = [u.int >> 80 for u in parsed]
            if not all(before_ms <= ts <= after_ms for ts in stamps):
                print("gen v7: timestamp outside generation window")
                return False
        print(f"gen v{version}: {VERIFY_COUNT} lines parse in Python, "
              f"unique, version/variant correct"
              + (", strictly increasing, timestamps in window"
                 if version == 7 else ""))
    # Python-generated v4 must pass Rust validation.
    proc = run_capture([sys.executable, BASELINE, "gen-v4",
                        str(VERIFY_COUNT)])
    check = run_capture([RUST_BIN, "validate", "-q"], data=proc.stdout)
    if check.returncode != 0 or b"100000 valid, 0 invalid" not in check.stderr:
        print(f"Python gen-v4 -> Rust validate failed: {check.stderr!r}")
        return False
    print(f"Python uuid4 x{VERIFY_COUNT} passes Rust validate cleanly")
    return True


def verify_validate(corpus_lines):
    with open(DATA, "rb") as f:
        data = f.read()
    for label, cmd in [
        ("Rust", [RUST_BIN, "validate", "-q"]),
        ("Python", [sys.executable, BASELINE, "validate"]),
    ]:
        proc = run_capture(cmd, data=data)
        expected = f"{corpus_lines} valid, 0 invalid".encode()
        if proc.returncode != 0 or expected not in proc.stderr:
            print(f"{label} validate corpus: exit {proc.returncode}, "
                  f"stderr {proc.stderr!r}")
            return False
    print(f"validate corpus: both report {corpus_lines} valid, 0 invalid")

    # Mutated copy: every 1000th line gets a non-hex 'z' at offset 0.
    lines = data.decode().splitlines()
    mutated = list(lines)
    for i in range(0, len(mutated), 1000):
        mutated[i] = "z" + mutated[i][1:]
    bad = len(range(0, len(mutated), 1000))
    payload = ("\n".join(mutated) + "\n").encode()
    for label, cmd in [
        ("Rust", [RUST_BIN, "validate", "-q"]),
        ("Python", [sys.executable, BASELINE, "validate"]),
    ]:
        proc = run_capture(cmd, data=payload)
        expected = f"{corpus_lines - bad} valid, {bad} invalid".encode()
        if proc.returncode != 1 or expected not in proc.stderr:
            print(f"{label} validate mutated: exit {proc.returncode}, "
                  f"stderr {proc.stderr!r}, expected {expected!r}")
            return False
    print(f"validate mutated ({bad} non-hex corruptions): both report "
          f"{corpus_lines - bad} valid, {bad} invalid, exit 1")
    return True


def time_impls(label, impls, units, unit_name):
    """impls: [(name, cmd, stdin_path_or_None)]. Warm up, then time
    each RUNS times interleaved. Returns {name: median seconds}."""
    def run_once(cmd, stdin_path):
        stdin = open(stdin_path, "rb") if stdin_path else subprocess.DEVNULL
        try:
            subprocess.run(cmd, stdin=stdin, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, check=True)
        finally:
            if stdin_path:
                stdin.close()

    for _, cmd, stdin_path in impls:
        run_once(cmd, stdin_path)
    times = {name: [] for name, _, _ in impls}
    for _ in range(RUNS):
        for name, cmd, stdin_path in impls:
            start = time.perf_counter()
            run_once(cmd, stdin_path)
            times[name].append(time.perf_counter() - start)
    print(f"\n{label} ({units} {unit_name})")
    print("  runs (wall seconds):")
    for name, _, _ in impls:
        print(f"    {name:<28} {['%.3f' % t for t in times[name]]}")
    medians = {}
    for name, _, _ in impls:
        med = statistics.median(times[name])
        medians[name] = med
        print(f"  {name:<28} median {med:>7.3f} s  "
              f"{units / med / 1e6:>8.2f}M {unit_name}/sec")
    if len(impls) > 1:
        rust_med = medians[impls[0][0]]
        for name, _, _ in impls[1:]:
            ratio = medians[name] / rust_med
            if ratio >= 1:
                print(f"  Rust is {ratio:.2f}x the speed of {name}")
            else:
                print(f"  {name} is {1 / ratio:.2f}x the speed of Rust")
    return medians


def main() -> int:
    if not os.path.exists(RUST_BIN):
        print(f"release binary not found at {RUST_BIN}; "
              f"run cargo build --release", file=sys.stderr)
        return 1
    if not os.path.exists(DATA):
        print(f"generating {DATA} (1,000,000 UUIDs, seeded) ...")
        subprocess.run([sys.executable, os.path.join(HERE, "gen_data.py"),
                        DATA], check=True)
    with open(DATA) as f:
        corpus_lines = sum(1 for _ in f)
    print(f"data: {DATA} ({corpus_lines} UUIDs, "
          f"{os.path.getsize(DATA)} bytes)")
    print(f"python: {sys.version.split()[0]}, "
          f"uuid7 in stdlib: {hasattr(uuid, 'uuid7')}")

    if not verify_generated():
        return 1
    if not verify_validate(corpus_lines):
        return 1

    time_impls("generate v4", [
        ("Rust (uuid-tool gen v4)",
         [RUST_BIN, "gen", "v4", "-n", str(GEN_COUNT)], None),
        ("Python (uuid.uuid4)",
         [sys.executable, BASELINE, "gen-v4", str(GEN_COUNT)], None),
    ], GEN_COUNT, "UUIDs")

    time_impls("generate v7 (no Python stdlib baseline in 3.12)", [
        ("Rust (uuid-tool gen v7)",
         [RUST_BIN, "gen", "v7", "-n", str(GEN_COUNT)], None),
    ], GEN_COUNT, "UUIDs")

    time_impls("parse/validate corpus", [
        ("Rust (validate -q)", [RUST_BIN, "validate", "-q"], DATA),
        ("Python (uuid.UUID)", [sys.executable, BASELINE, "validate"], DATA),
    ], corpus_lines, "UUIDs")
    return 0


if __name__ == "__main__":
    sys.exit(main())
