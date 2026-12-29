#!/usr/bin/env python3
"""Generate the seeded benchmark corpus: 1,000,000 path-like lines.

Usage: gen_data.py OUTPUT_PATH

Seed 42, byte-identical every run. Paths look like a source tree:
weighted directories, module-ish file stems (some test_-prefixed, some
numbered), weighted extensions, plus ~5% top-level files with no
directory (so `**/*.py` zero-segment matches actually occur).
"""

import random
import sys

LINES = 1_000_000

DIRS = [
    ("src", 22), ("src/utils", 8), ("src/parser", 6), ("tests", 12),
    ("docs", 8), ("bench", 4), ("crates/core/src", 10),
    ("crates/cli/src", 6), ("examples", 5), ("assets/img", 3),
    ("data/raw", 3), ("scripts", 3), ("", 5),
]
STEMS = [
    "main", "lib", "parser", "lexer", "token", "config", "utils",
    "helper", "reader", "writer", "buffer", "cache", "index", "query",
    "engine", "runtime", "server", "client", "handler", "router",
    "model", "schema", "migrate", "seed", "report", "export", "import",
    "validate", "format", "render", "widget", "layout", "theme",
    "auth", "session", "logger", "metrics", "worker", "queue", "store",
]
EXTS = [("rs", 45), ("py", 20), ("md", 12), ("toml", 8), ("json", 8), ("txt", 7)]


def weighted(rng, pairs):
    total = sum(w for _, w in pairs)
    pick = rng.randrange(total)
    for value, weight in pairs:
        if pick < weight:
            return value
        pick -= weight
    return pairs[-1][0]


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: gen_data.py OUTPUT_PATH", file=sys.stderr)
        return 2
    rng = random.Random(42)
    out = []
    for _ in range(LINES):
        directory = weighted(rng, DIRS)
        stem = rng.choice(STEMS)
        roll = rng.random()
        if roll < 0.15:
            stem = "test_" + stem
        elif roll < 0.25:
            stem = stem + "_test"
        elif roll < 0.40:
            stem = f"{stem}_{rng.randrange(100)}"
        name = f"{stem}.{weighted(rng, EXTS)}"
        out.append(f"{directory}/{name}" if directory else name)
    with open(sys.argv[1], "w", encoding="utf-8", newline="\n") as fh:
        fh.write("\n".join(out))
        fh.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
