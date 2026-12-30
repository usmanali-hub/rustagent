#!/usr/bin/env python3
"""Python baseline: difflib.unified_diff over the whole files.

This is what a Python user reaches for first: read both files, split
into lines, unified_diff with default settings (autojunk on, 3 lines
of context), write to stdout. Exit 0 if identical, 1 if different,
matching diff(1) so the bench can time both the same way.
"""

import difflib
import sys


def main() -> int:
    path_a, path_b = sys.argv[1], sys.argv[2]
    with open(path_a, newline="") as fh:
        a_lines = fh.readlines()
    with open(path_b, newline="") as fh:
        b_lines = fh.readlines()
    out = sys.stdout
    differed = False
    for line in difflib.unified_diff(a_lines, b_lines,
                                     fromfile=path_a, tofile=path_b, n=3):
        differed = True
        out.write(line)
    return 1 if differed else 0


if __name__ == "__main__":
    sys.exit(main())
