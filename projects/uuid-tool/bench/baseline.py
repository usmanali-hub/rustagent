#!/usr/bin/env python3
"""Equivalent Python baseline for uuid-tool: stdlib `uuid`.

Usage:
  baseline.py gen-v4 N     print N uuid.uuid4() values, one per line
  baseline.py validate     read UUIDs from stdin, one per line; print
                           the summary to stderr, exit 1 if any invalid

Same shape as the Rust tool so the comparison is implementation
against implementation: generation formats and writes every UUID,
validation parses every line and reports counts the same way.

What the stdlib calls actually are, stated plainly because it decides
the result: `uuid.uuid4()` draws 16 bytes from `os.urandom` per call
(a syscall per UUID, no buffering) and builds a `UUID` object;
`str()` then formats it. `uuid.UUID(text)` is a Python-level parser:
it strips braces/urn/hyphens, then converts hex via `int(x, 16)`.
There is no `uuid7` in this Python (3.12; it arrived in 3.14), so
v7 generation has no stdlib baseline and is reported Rust-only.
"""

import sys
import uuid


def gen_v4(count: int) -> int:
    out = sys.stdout
    # Join in blocks so the baseline is not paying a write call per
    # line; the Rust side writes through a 256 KiB buffer.
    block = []
    for _ in range(count):
        block.append(str(uuid.uuid4()))
        if len(block) >= 8192:
            out.write("\n".join(block))
            out.write("\n")
            block.clear()
    if block:
        out.write("\n".join(block))
        out.write("\n")
    out.flush()
    return 0


def validate() -> int:
    valid = 0
    invalid = 0
    for line in sys.stdin:
        text = line.rstrip("\r\n")
        if not text:
            continue
        try:
            uuid.UUID(text)
            valid += 1
        except ValueError:
            invalid += 1
    print(f"{valid} valid, {invalid} invalid", file=sys.stderr)
    return 0 if invalid == 0 else 1


def main() -> int:
    if len(sys.argv) == 3 and sys.argv[1] == "gen-v4":
        return gen_v4(int(sys.argv[2]))
    if len(sys.argv) == 2 and sys.argv[1] == "validate":
        return validate()
    print("usage: baseline.py {gen-v4 N|validate}", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
