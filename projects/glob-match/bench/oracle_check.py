#!/usr/bin/env python3
"""Correctness oracle: Rust glob-match vs Python fnmatch.fnmatchcase.

Generates a seeded corpus of patterns x strings on the subset where
the two implementations are defined to agree, runs the Rust CLI once
per pattern over the strings file, and compares the matched lines
exactly (order and duplicates included) against fnmatchcase.

Shared subset (deliberate differences are excluded and documented in
the project README):
- no `**` segments (fnmatch requires the slash; glob-match allows
  zero segments), and no adjacent `*` pieces that would form `**`
- no backslash escapes (fnmatch treats backslash as a literal)
- no `[^...]` negation (fnmatch treats `^` as a class member)
- no reversed ranges `[z-a]` (glob-match errors; fnmatch never matches)
- no `[]` / `[!]` (glob-match errors; fnmatch treats them as literals)
- case-sensitive both sides (fnmatchcase, not fnmatch)

Everything else is in play: `*`, `?`, classes, `[!...]` negation,
ranges, `]`/`-` as first/last class members, literal braces, `/` in
patterns and strings (both match `/` with `*`/`?`/classes), empty
pattern, empty string, uppercase, digits, dots.

Usage: oracle_check.py [path-to-glob-match-binary]
Prerequisite: cargo build --release
"""

import fnmatch
import os
import random
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
DEFAULT_BIN = os.path.join(PROJECT, "target", "release", "glob-match")

SEED = 20261229
N_RANDOM_PATTERNS = 400
N_RANDOM_STRINGS = 2000

FIXED_PATTERNS = [
    "", "*", "?", "??", "*.rs", "src/*.rs", "*a*a*b", "a?c", "[abc]*",
    "[!abc]*", "[a-c]x", "[!a-c]*", "[]a]", "[!]a]", "[a-]", "[-a]",
    "[a-c-e]", "[--0]", "{a,b}", "file[0-9].txt", "*test*", "a/*/c",
    "[a-z]*.md", "*.*", ".hidden", "[.]hidden",
]
FIXED_STRINGS = [
    "", "a", "b", "c", "x", "]", "-", ".", "/", "ab", "a/b", "src/main.rs",
    "main.rs", "main.py", "file7.txt", "filex.txt", "{a,b}", ".hidden",
    "test_main.rs", "a/b/c", "README.md", "5", "_", "A", "aXc", "aaab",
]

LITERAL_PIECES = list("abcxyz01._-/AB")
CLASS_PIECES = [
    "[abc]", "[!abc]", "[a-c]", "[!a-c]", "[a-cx]", "[!0-9]", "[]a]",
    "[!]a]", "[a-]", "[-a]", "[a-z]", "[!a-z]", "[.]", "[0-9a-f]",
]
STRING_ALPHABET = "abcxyz01._-/AB"


def gen_patterns(rng):
    patterns = list(FIXED_PATTERNS)
    for _ in range(N_RANDOM_PATTERNS):
        pieces = []
        for _ in range(rng.randrange(1, 7)):
            roll = rng.random()
            if roll < 0.45:
                pieces.append(rng.choice(LITERAL_PIECES))
            elif roll < 0.65:
                # Never adjacent to another *: `**` is out of subset.
                if pieces and pieces[-1] == "*":
                    pieces.append(rng.choice(LITERAL_PIECES))
                else:
                    pieces.append("*")
            elif roll < 0.80:
                pieces.append("?")
            else:
                pieces.append(rng.choice(CLASS_PIECES))
        patterns.append("".join(pieces))
    return patterns


def gen_strings(rng):
    strings = list(FIXED_STRINGS)
    for _ in range(N_RANDOM_STRINGS):
        length = rng.randrange(0, 13)
        strings.append("".join(rng.choice(STRING_ALPHABET) for _ in range(length)))
    # A few path-like strings so `*.rs`-style patterns bite.
    for _ in range(200):
        strings.append(
            rng.choice(["src", "tests", "docs", "a/b"])
            + "/"
            + rng.choice(["main", "test_x", "lib", "a"])
            + rng.choice([".rs", ".py", ".md", ".txt"])
        )
    return strings


def main() -> int:
    binary = sys.argv[1] if len(sys.argv) > 1 else DEFAULT_BIN
    if not os.path.exists(binary):
        print(f"binary not found at {binary}; run cargo build --release",
              file=sys.stderr)
        return 1
    rng = random.Random(SEED)
    patterns = gen_patterns(rng)
    strings = gen_strings(rng)

    with tempfile.NamedTemporaryFile(
        "w", encoding="utf-8", newline="\n", delete=False, suffix=".txt"
    ) as fh:
        fh.write("\n".join(strings) + "\n")
        strings_path = fh.name

    disagreements = 0
    examples = []
    try:
        for pattern in patterns:
            proc = subprocess.run(
                [binary, "--", pattern, strings_path],
                capture_output=True, text=True,
            )
            if proc.returncode not in (0, 1):
                print(f"Rust error for pattern {pattern!r}: "
                      f"exit {proc.returncode} {proc.stderr}")
                return 1
            rust_matched = proc.stdout.splitlines()
            python_matched = [
                s for s in strings if fnmatch.fnmatchcase(s, pattern)
            ]
            if rust_matched != python_matched:
                # Count per-string disagreements for the report.
                rust_set = {}
                for s in rust_matched:
                    rust_set[s] = rust_set.get(s, 0) + 1
                for s in strings:
                    expected = fnmatch.fnmatchcase(s, pattern)
                    got = rust_set.get(s, 0) > 0
                    if rust_set.get(s, 0) > 0:
                        rust_set[s] -= 1
                    if expected != got:
                        disagreements += 1
                        if len(examples) < 10:
                            examples.append((pattern, s, expected))
    finally:
        os.unlink(strings_path)

    cases = len(patterns) * len(strings)
    print(f"patterns: {len(patterns)}  strings: {len(strings)}  "
          f"cases: {cases:,}")
    print(f"disagreements: {disagreements}")
    for pattern, s, expected in examples:
        print(f"  pattern={pattern!r} string={s!r} fnmatch={expected}")
    return 1 if disagreements else 0


if __name__ == "__main__":
    sys.exit(main())
