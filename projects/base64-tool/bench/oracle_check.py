#!/usr/bin/env python3
"""Oracle check: base64-tool (Rust CLI) against Python's `base64` module.

Encode: every length 0..130 (all length-mod-3 and line-wrap boundary
classes), plus seeded random larger sizes, in standard, URL-safe,
wrapped and no-wrap modes — stdout must be byte-identical to the
Python oracle (`b64encode`, `urlsafe_b64encode`, `encodebytes`).

Decode: Python-encoded data (wrapped, no-wrap, URL-safe) must decode
back to the exact original bytes through the Rust CLI.

Invalid input: cases Python and coreutils accept but strict decode
rejects by design (non-canonical trailing bits, unpadded input) are
checked to be rejected, and named as deliberate divergences, not
counted as disagreements. Genuinely invalid input must be rejected.

Prerequisite: cargo build --release
"""

import base64
import os
import random
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
RUST_BIN = os.path.join(PROJECT, "target", "release", "base64-tool")


def run_rust(args, data):
    proc = subprocess.run([RUST_BIN] + args, input=data, capture_output=True)
    return proc.returncode, proc.stdout, proc.stderr


def main() -> int:
    if not os.path.exists(RUST_BIN):
        print(f"release binary not found at {RUST_BIN}; run cargo build --release",
              file=sys.stderr)
        return 1

    rng = random.Random(20261231)
    lengths = list(range(0, 131)) + [255, 256, 257, 1000, 4095, 4096,
                                     4097, 9999, 10000, 65536, 100003]
    cases = 0
    failures = 0

    for length in lengths:
        data = rng.randbytes(length)
        checks = [
            # (rust args, python oracle bytes)
            ([], base64.encodebytes(data)),
            (["--no-wrap"], base64.b64encode(data)),
            (["--url-safe", "--no-wrap"], base64.urlsafe_b64encode(data)),
            (["-w", "8"], None),  # wrap checked by line shape below
        ]
        for args, expected in checks:
            code, out, err = run_rust(args, data)
            cases += 1
            if code != 0:
                print(f"FAIL len={length} args={args}: exit {code}: {err!r}")
                failures += 1
            elif expected is not None and out != expected:
                print(f"FAIL len={length} args={args}: output differs from Python oracle")
                failures += 1
            elif expected is None:
                lines = out.split(b"\n")
                if out.replace(b"\n", b"") != base64.b64encode(data) or \
                        any(len(line) > 8 for line in lines):
                    print(f"FAIL len={length} args={args}: bad -w 8 wrapping")
                    failures += 1

        # Decode what Python encoded, in each mode.
        for args, encoded in [
            (["-d"], base64.encodebytes(data)),
            (["-d"], base64.b64encode(data)),
            (["-d", "--url-safe"], base64.urlsafe_b64encode(data)),
        ]:
            code, out, err = run_rust(args, encoded)
            cases += 1
            if code != 0 or out != data:
                print(f"FAIL decode len={length} args={args}: exit {code}")
                failures += 1

    # Deliberate divergences: strict decode rejects these; Python's
    # b64decode (validate=True where noted) and/or coreutils accept.
    divergences = [
        (b"Zh==", "non-canonical trailing bits (Python/coreutils accept)"),
        (b"Zm9=", "non-canonical trailing bits (Python/coreutils accept)"),
        (b"Zg", "unpadded input (coreutils decodes it, then errors)"),
        (b"Zm9v YmFy", "embedded space (Python validate=False discards it)"),
    ]
    for data, why in divergences:
        code, _, _ = run_rust(["-d"], data)
        cases += 1
        if code == 0:
            print(f"FAIL divergence {data!r} ({why}): Rust accepted it")
            failures += 1
        else:
            print(f"divergence confirmed: {data!r} rejected — {why}")

    # Genuinely invalid input must be rejected.
    for data in [b"Zm9!", b"====", b"Z===", b"Zg==Zg==", b"Zm=v", b"Z"]:
        code, _, _ = run_rust(["-d"], data)
        cases += 1
        if code == 0:
            print(f"FAIL invalid {data!r}: Rust accepted it")
            failures += 1

    print(f"oracle check: {cases} cases, {failures} failures "
          f"({len(lengths)} lengths x encode/decode modes vs Python base64)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
