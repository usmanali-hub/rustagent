#!/usr/bin/env python3
"""Generate the benchmark file pair into /tmp (never into the repo).

File A: 50,000 unique code-like lines. File B: A with scattered edits
from a fixed seed — about 1% of lines modified, 0.5% deleted, and a
new unique line inserted after about 0.5% of lines. Unique lines are
the realistic case for source files and exercise the anchor-splitting
path; the exact edit counts are printed so the bench can state them.
"""

import random
import sys

FILE_A = "/tmp/diff-lines-bench-a.txt"
FILE_B = "/tmp/diff-lines-bench-b.txt"
LINES = 50_000


def main() -> int:
    rng = random.Random(42)
    a_lines = []
    for i in range(LINES):
        value = (i * 2654435761) % 100_000
        a_lines.append(
            f"module_{i % 500:03d} function_{i:05d} value = {value:05d}"
            f"  # payload {i}\n")
    b_lines = []
    modified = deleted = inserted = 0
    for i, line in enumerate(a_lines):
        roll = rng.random()
        if roll < 0.005:
            deleted += 1
            continue
        if roll < 0.015:
            value = (i * 40503) % 100_000
            b_lines.append(
                f"module_{i % 500:03d} function_{i:05d} value = {value:05d}"
                f"  # payload {i} changed\n")
            modified += 1
        else:
            b_lines.append(line)
        if rng.random() < 0.005:
            b_lines.append(f"inserted_{inserted:05d} extra = {inserted}\n")
            inserted += 1
    with open(FILE_A, "w") as fh:
        fh.writelines(a_lines)
    with open(FILE_B, "w") as fh:
        fh.writelines(b_lines)
    print(f"generated {FILE_A} ({len(a_lines):,} lines) and "
          f"{FILE_B} ({len(b_lines):,} lines): {modified:,} modified, "
          f"{deleted:,} deleted, {inserted:,} inserted "
          f"(seed 42)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
