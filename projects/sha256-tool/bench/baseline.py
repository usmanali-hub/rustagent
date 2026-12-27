#!/usr/bin/env python3
"""Equivalent Python baseline for sha256-tool: hashlib, streaming.

Same shape as the Rust tool — 256 KiB read chunks, digest printed in
sha256sum format — so the comparison is compression implementation
against compression implementation. Note what hashlib is: CPython's
hashlib delegates to OpenSSL, which on this machine uses the CPU's
SHA-NI instructions. This baseline is therefore hardware-accelerated C,
not Python bytecode; there is no per-byte Python work to beat.
"""

import hashlib
import sys

CHUNK = 256 * 1024


def hash_stream(stream) -> str:
    h = hashlib.sha256()
    while True:
        chunk = stream.read(CHUNK)
        if not chunk:
            break
        h.update(chunk)
    return h.hexdigest()


def main() -> int:
    names = sys.argv[1:] or ["-"]
    failed = False
    for name in names:
        try:
            if name == "-":
                digest = hash_stream(sys.stdin.buffer)
            else:
                with open(name, "rb") as f:
                    digest = hash_stream(f)
        except OSError as err:
            print(f"baseline.py: {name}: {err}", file=sys.stderr)
            failed = True
            continue
        print(f"{digest}  {name}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
