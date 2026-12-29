#!/usr/bin/env python3
"""Python baseline for glob-match: fnmatch, compiled once.

Usage: baseline.py PATTERN FILE [--count]

This is `fnmatch.fnmatchcase` with the per-call cache lookup removed:
`fnmatch.translate` + `re.compile` is exactly what fnmatchcase runs
underneath. The whole file is read and split up front (a strong
baseline: no per-line Python I/O), then each line is tested against
the compiled regex in a tight loop.

`**` patterns: fnmatch has no zero-segment `**` (`**/*.py` requires a
slash in fnmatch), so the two `**` benchmark patterns are rewritten to
their fnmatch equivalents below. Because fnmatch `*` crosses `/`, the
equivalent of `**/*.py` is simply `*.py`, and of `crates/**/*.rs`
simply `crates/*.rs`. run_bench.py verifies byte-identical output
against the Rust tool before timing, so the equivalence is checked,
not assumed.
"""

import fnmatch
import re
import sys

FNMATCH_EQUIVALENTS = {
    "**/*.py": ["*.py"],
    "crates/**/*.rs": ["crates/*.rs"],
}


def main() -> int:
    args = [a for a in sys.argv[1:] if a != "--count"]
    count_only = "--count" in sys.argv[1:]
    if len(args) != 2:
        print("usage: baseline.py PATTERN FILE [--count]", file=sys.stderr)
        return 2
    pattern, path = args
    regexes = [
        re.compile(fnmatch.translate(p))
        for p in FNMATCH_EQUIVALENTS.get(pattern, [pattern])
    ]
    with open(path, encoding="utf-8") as fh:
        lines = fh.read().splitlines()
    if len(regexes) == 1:
        match = regexes[0].match
        matched = [line for line in lines if match(line)]
    else:
        matched = [
            line for line in lines if any(r.match(line) for r in regexes)
        ]
    if count_only:
        print(len(matched))
    elif matched:
        sys.stdout.write("\n".join(matched) + "\n")
    return 0 if matched else 1


if __name__ == "__main__":
    sys.exit(main())
