#!/usr/bin/env python3
"""Oracle check: uuid-tool (Rust CLI) against Python's `uuid` module.

Claimed agreement, checked case by case:
  - Canonical valid UUIDs (versions 1-8, every RFC variant nibble,
    nil, max, uppercase spellings, seeded random): Rust `inspect`
    must report the same canonical text, version and variant as
    Python, and the same timestamp where one exists (v7 Unix ms,
    v1/v6 Gregorian ticks converted to Unix ms).
  - Structurally invalid strings both reject (non-hex digits, wrong
    lengths): Rust must reject, Python must reject.
  - Generated output: Rust `gen v4` / `gen v7` lines must parse in
    Python with the right version/variant; v7 lines strictly
    increasing with timestamps inside the generation window.

Deliberate divergences, pinned so they stay deliberate: strict
parsing rejects forms Python's lenient parser accepts — hyphen-less,
braced and urn: forms, misplaced hyphens, version 0 or 9-15, and
non-RFC variants. Each is checked to be accepted by Python and
rejected by Rust (with the pinned error offset where applicable).

Prerequisite: cargo build --release
"""

import os
import random
import subprocess
import sys
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
RUST_BIN = os.path.join(PROJECT, "target", "release", "uuid-tool")

GREGORIAN_TO_UNIX_100NS = 122_192_928_000_000_000

cases = 0
failures = 0


def check(condition, label):
    global cases, failures
    cases += 1
    if not condition:
        failures += 1
        print(f"FAIL: {label}")


def rust_inspect(text):
    proc = subprocess.run([RUST_BIN, "inspect", text],
                          capture_output=True, text=True)
    fields = {}
    for line in proc.stdout.splitlines():
        if ": " in line:
            key, value = line.split(": ", 1)
            fields[key] = value
    return proc.returncode, fields, proc.stderr


def python_timestamp_ms(u):
    if u.version == 7:
        return u.int >> 80
    if u.version == 1:
        return (u.time - GREGORIAN_TO_UNIX_100NS) // 10_000
    if u.version == 6:
        ticks = ((u.int >> 80) << 12) | ((u.int >> 64) & 0x0FFF)
        return (ticks - GREGORIAN_TO_UNIX_100NS) // 10_000
    return None


def check_valid(text):
    """Rust and Python must agree on every field of a valid UUID."""
    u = uuid.UUID(text)
    code, fields, err = rust_inspect(text)
    check(code == 0, f"inspect {text}: exit {code}: {err.strip()}")
    if code != 0:
        return
    check(fields.get("uuid") == str(u),
          f"{text}: canonical {fields.get('uuid')} != python {u}")
    expected_version = "none" if u.version is None else str(u.version)
    rust_version = fields.get("version", "").split(" ")[0]
    check(rust_version == expected_version,
          f"{text}: version {rust_version} != python {expected_version}")
    # Variant wording: Rust says RFC 9562, Python (pre-3.14) says
    # RFC 4122; compare the substance, not the RFC number.
    rust_variant = fields.get("variant", "").replace("9562", "4122")
    check(rust_variant.startswith(u.variant),
          f"{text}: variant {rust_variant!r} != python {u.variant!r}")
    expected_ts = python_timestamp_ms(u)
    if expected_ts is None:
        check("timestamp_unix_ms" not in fields,
              f"{text}: unexpected timestamp {fields.get('timestamp_unix_ms')}")
    else:
        check(fields.get("timestamp_unix_ms") == str(expected_ts),
              f"{text}: timestamp {fields.get('timestamp_unix_ms')} "
              f"!= python {expected_ts}")


def main() -> int:
    if not os.path.exists(RUST_BIN):
        print(f"release binary not found at {RUST_BIN}; "
              f"run cargo build --release", file=sys.stderr)
        return 1

    rng = random.Random(20270101)

    # Known vectors + nil/max + every version/variant combination.
    check_valid("017f22e2-79b0-7cc3-98c4-dc0c0c07398f")   # RFC 9562 v7
    check_valid("6ba7b810-9dad-11d1-80b4-00c04fd430c8")   # v1 DNS ns
    check_valid("1d19dad6-ba7b-6810-80b4-00c04fd430c8")   # v6, same instant
    check_valid("00000000-0000-0000-0000-000000000000")   # nil
    check_valid("ffffffff-ffff-ffff-ffff-ffffffffffff")   # max
    check_valid("550E8400-E29B-41D4-A716-446655440000")   # uppercase
    for version in range(1, 9):
        for variant in (8, 9, 0xA, 0xB):
            check_valid(f"550e8400-e29b-{version:x}1d4-{variant:x}716-"
                        f"446655440000")

    # Seeded random valid UUIDs across all versions.
    for _ in range(240):
        b = bytearray(rng.randbytes(16))
        b[6] = (b[6] & 0x0F) | ((rng.randrange(8) + 1) << 4)
        b[8] = (b[8] & 0x3F) | 0x80
        check_valid(str(uuid.UUID(bytes=bytes(b))))

    # Bulk agreement through validate: 20k valid lines, all accepted
    # by both (Python side checked here, Rust via exit code + count).
    bulk = []
    for _ in range(20_000):
        b = bytearray(rng.randbytes(16))
        b[6] = (b[6] & 0x0F) | 0x40
        b[8] = (b[8] & 0x3F) | 0x80
        bulk.append(str(uuid.UUID(bytes=bytes(b))))
    for text in bulk:
        uuid.UUID(text)  # Python accepts every one
    proc = subprocess.run([RUST_BIN, "validate", "-q"],
                          input="\n".join(bulk) + "\n",
                          capture_output=True, text=True)
    check(proc.returncode == 0 and "20000 valid, 0 invalid" in proc.stderr,
          f"bulk validate: exit {proc.returncode}, stderr {proc.stderr!r}")

    # Structurally invalid: both must reject.
    both_reject = [
        "",
        "not-a-uuid",
        "550e8400-e29b-41d4-a716-44665544000",    # 35 chars
        "550e8400-e29b-41d4-a716-4466554400000",  # 37 chars
        "g50e8400-e29b-41d4-a716-446655440000",   # non-hex at 0
        "550e8400-e29b-41d4-a716-44665544000z",   # non-hex at 35
        "550e8400-e29b-41d4-a716-44665544 000",   # space inside
        "550e8400-e29b-41d4-a716-44665544000+",   # punctuation
        "zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz",
    ]
    for text in both_reject:
        try:
            uuid.UUID(text)
            python_ok = True
        except ValueError:
            python_ok = False
        code, _, _ = rust_inspect(text)
        check(not python_ok and code != 0,
              f"both-reject {text!r}: python_ok={python_ok}, rust exit={code}")

    # Deliberate divergences: Python accepts, strict Rust rejects.
    # (text, expected offset in Rust's error, or None for length errors)
    divergences = [
        ("550e8400e29b41d4a716446655440000", None, "hyphen-less"),
        ("{550e8400-e29b-41d4-a716-446655440000}", None, "braces"),
        ("urn:uuid:550e8400-e29b-41d4-a716-446655440000", None, "urn:"),
        ("550e840-0e29b-41d4-a716-446655440000", 7, "misplaced hyphen"),
        ("550e8400-e29b-01d4-a716-446655440000", 14, "version 0"),
        ("550e8400-e29b-91d4-a716-446655440000", 14, "version 9"),
        ("550e8400-e29b-41d4-c716-446655440000", 19, "Microsoft variant"),
        ("550e8400-e29b-41d4-0716-446655440000", 19, "NCS variant"),
        ("550e8400-e29b-41d4-e716-446655440000", 19, "future variant"),
    ]
    for text, offset, why in divergences:
        try:
            uuid.UUID(text)
            python_ok = True
        except ValueError:
            python_ok = False
        code, _, err = rust_inspect(text)
        offset_ok = offset is None or f"offset {offset}" in err
        check(python_ok and code != 0 and offset_ok,
              f"divergence {why} {text!r}: python_ok={python_ok}, "
              f"rust exit={code}, stderr={err.strip()!r}")
        if python_ok and code != 0:
            print(f"divergence confirmed: {why} rejected by Rust, "
                  f"accepted by Python")

    # Generated output cross-checked in Python.
    for version in (4, 7):
        before_ms = int(time.time() * 1000)
        proc = subprocess.run([RUST_BIN, "gen", f"v{version}", "-n", "2000"],
                              capture_output=True, text=True)
        after_ms = int(time.time() * 1000)
        lines = proc.stdout.splitlines()
        check(proc.returncode == 0 and len(lines) == 2000,
              f"gen v{version}: exit {proc.returncode}, {len(lines)} lines")
        parsed = [uuid.UUID(line) for line in lines]
        check(all(u.version == version for u in parsed),
              f"gen v{version}: wrong version in output")
        check(all(u.variant == "specified in RFC 4122" for u in parsed),
              f"gen v{version}: wrong variant in output")
        check(len(set(lines)) == 2000, f"gen v{version}: duplicates")
        if version == 7:
            check(lines == sorted(lines) and len(set(lines)) == 2000,
                  "gen v7: not strictly increasing")
            stamps = [u.int >> 80 for u in parsed]
            check(all(before_ms <= ts <= after_ms for ts in stamps),
                  f"gen v7: timestamp outside {before_ms}..{after_ms}")

    print(f"oracle check: {cases} cases, {failures} failures "
          f"(valid-field agreement, both-reject, "
          f"{len(divergences)} pinned divergences, generated output; "
          f"plus 20,000-line bulk validate)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
