#!/usr/bin/env python3
"""Generate the benchmark file: 64 MiB of seeded pseudo-random bytes.

Usage: gen_data.py OUTPUT_PATH
Seed 42 via random.Random, written in 1 MiB chunks. Random bytes keep
the file honest — every byte value appears, so the encoder and decoder
see the full alphabet, not a compressible or repeating pattern.
"""

import random
import sys

SIZE = 64 * 1024 * 1024


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: gen_data.py OUTPUT_PATH", file=sys.stderr)
        return 2
    rng = random.Random(42)
    remaining = SIZE
    with open(sys.argv[1], "wb") as f:
        while remaining > 0:
            chunk = rng.randbytes(min(1024 * 1024, remaining))
            f.write(chunk)
            remaining -= len(chunk)
    return 0


if __name__ == "__main__":
    sys.exit(main())
