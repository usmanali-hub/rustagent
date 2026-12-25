#!/usr/bin/env python3
"""Generate the deterministic dedup-lines benchmark corpus.

500,000 lines sampled (seed 42, byte-identical every run) with Zipf-like
weights from a pool of 60,000 unique log-style lines, so duplicates are
heavy-tailed the way repeated log lines are: a hot head repeats often,
the tail rarely. Prints the exact unique count so the duplicate rate is
known, not assumed.

Usage: gen_data.py <output-path>
"""

import random
import sys

LINES = 500_000
POOL = 60_000
SEED = 42

ACTIONS = ["login", "logout", "fetch", "update", "delete", "search", "upload", "export"]
RESOURCES = ["users", "orders", "items", "reports", "sessions", "files", "teams", "invoices"]
STATUSES = [200, 200, 200, 201, 204, 301, 404, 500]


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: gen_data.py <output-path>", file=sys.stderr)
        return 2
    rng = random.Random(SEED)
    pool = []
    for i in range(POOL):
        pool.append(
            f"{i:06d} user-{i % 5000:04d} action={ACTIONS[i % len(ACTIONS)]} "
            f"path=/api/{RESOURCES[(i // 7) % len(RESOURCES)]}/{i % 10000} "
            f"status={STATUSES[i % len(STATUSES)]}"
        )
    # Zipf-like weights: line rank r has weight 1/(r+10).
    weights = [1.0 / (r + 10) for r in range(POOL)]
    lines = rng.choices(pool, weights=weights, k=LINES)
    unique = len(set(lines))
    with open(sys.argv[1], "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(lines))
        f.write("\n")
    print(f"wrote {LINES} lines ({unique} unique, "
          f"{LINES - unique} duplicates, {(LINES - unique) / LINES:.1%} duplicate rate) "
          f"to {sys.argv[1]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
