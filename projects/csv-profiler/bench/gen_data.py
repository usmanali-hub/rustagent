#!/usr/bin/env python3
"""Generate the deterministic benchmark CSV: 200,000 rows x 8 columns.

Seed 42, byte-identical every run. Columns exercise the profiler's paths:
an integer id, a string user from a small pool, a float score, a boolean,
a city (some values contain commas and must be quoted), a float amount
with ~5% empty, a mixed code column (mostly integers, some strings), and
a note (occasional embedded quotes and newlines, always quoted then).
Every 5000th data row is ragged-short (last field dropped) and every
7000th is ragged-long (extra field appended), so the ragged counters are
exercised too. Written with the csv module so quoting is standard.
"""

import csv
import random
import sys

ROWS = 200_000
SEED = 42

USERS = [f"user_{i:03d}" for i in range(120)]
CITIES = ["Austin, TX", "Denver", "Miami, FL", "Seattle", "Chicago",
          "Portland, OR", "Boston", "Phoenix", "Atlanta, GA", "Dallas"]
NOTES = ["ok", "needs review", "follow up", "n/a", "shipped", "pending"]


def main() -> int:
    out_path = sys.argv[1] if len(sys.argv) > 1 else "/tmp/csv-profiler-bench.csv"
    rng = random.Random(SEED)
    with open(out_path, "w", newline="") as fh:
        w = csv.writer(fh)
        w.writerow(["id", "user", "score", "active", "city", "amount", "code", "note"])
        for i in range(1, ROWS + 1):
            amount = "" if rng.random() < 0.05 else f"{rng.uniform(1, 9999):.2f}"
            code = str(rng.randint(100, 999)) if rng.random() < 0.9 else rng.choice(
                ["N/A", "TBD", "x1"])
            note = rng.choice(NOTES)
            r = rng.random()
            if r < 0.01:
                note = 'said "check twice"'
            elif r < 0.02:
                note = "first line\nsecond line"
            row = [
                i,
                rng.choice(USERS),
                f"{rng.gauss(72, 15):.3f}",
                "true" if rng.random() < 0.7 else "false",
                rng.choice(CITIES),
                amount,
                code,
                note,
            ]
            if i % 5000 == 0:
                row = row[:-1]  # ragged short
            if i % 7000 == 0:
                row = row + ["extra"]  # ragged long
            w.writerow(row)
    print(f"wrote {ROWS} rows to {out_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
