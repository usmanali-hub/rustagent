#!/usr/bin/env python3
"""Generate the benchmark corpus: 1,000,000 canonical v4 UUIDs, one
per line (37 MB), seeded so the file is reproducible. Written to the
path given as argv[1] (run_bench.py puts it in /tmp, never committed).
"""

import random
import sys
import uuid

COUNT = 1_000_000
SEED = 20270101


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: gen_data.py OUTPUT_PATH", file=sys.stderr)
        return 2
    rng = random.Random(SEED)
    with open(sys.argv[1], "w") as f:
        for _ in range(COUNT):
            b = bytearray(rng.randbytes(16))
            b[6] = (b[6] & 0x0F) | 0x40
            b[8] = (b[8] & 0x3F) | 0x80
            f.write(str(uuid.UUID(bytes=bytes(b))))
            f.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
