#!/usr/bin/env python3
"""Generate the seeded json-flatten benchmark corpus.

Usage: gen_data.py OUTPUT

A JSON array of 100,000 records, each with nested objects, arrays of
objects, strings, integers, floats, booleans, nulls, and occasional
empty containers — roughly 35 MB and about 2.5M leaves. Seed 42:
byte-identical every run.
"""

import json
import random
import sys

RECORDS = 100_000

FIRST = ("ada bo cy dee eli fay gil hal ida jon kim lou mae ned ora pam "
         "quin rae sam tia uma val wes xia yan zoe").split()
LAST = ("adler baker clark davis evans fisher garcia harris irwin jones "
        "kim lopez martin nguyen owens patel quinn ross smith turner").split()
CITY = ("austin boston chicago denver eugene fresno galveston honolulu "
        "ithaca jackson knoxville laramie memphis nashville oakland "
        "portland quincy reno salem tucson").split()
TAG = ("alpha beta gamma delta epsilon zeta eta theta iota kappa lambda "
       "mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega").split()
ITEM = ("widget gadget sprocket flange bracket housing sensor actuator "
        "valve gasket bearing coupling manifold relay switch harness").split()


def record(rng, i):
    rec = {
        "id": i,
        "name": rng.choice(FIRST) + " " + rng.choice(LAST),
        "email": f"user{i}@example.com",
        "active": rng.random() < 0.8,
        "score": round(rng.uniform(0, 100), 2),
        "visits": rng.randint(0, 500),
        "note": None if rng.random() < 0.3 else rng.choice(TAG) + " " + rng.choice(TAG),
        "tags": [rng.choice(TAG) for _ in range(rng.randint(0, 4))],
        "address": {
            "street": f"{rng.randint(1, 9999)} {rng.choice(LAST)} street",
            "city": rng.choice(CITY),
            "zip": f"{rng.randint(10000, 99999)}",
            "geo": {"lat": round(rng.uniform(-90, 90), 6),
                    "lng": round(rng.uniform(-180, 180), 6)},
        },
        "items": [
            {"sku": f"SKU-{rng.randint(1000, 9999)}",
             "kind": rng.choice(ITEM),
             "qty": rng.randint(1, 20),
             "price": round(rng.uniform(1, 500), 2)}
            for _ in range(rng.randint(1, 3))
        ],
        "meta": {"source": rng.choice(TAG), "flags": [rng.random() < 0.5
                                                      for _ in range(3)]},
    }
    if rng.random() < 0.05:
        rec["extra"] = {}
    if rng.random() < 0.05:
        rec["history"] = []
    return rec


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: gen_data.py OUTPUT", file=sys.stderr)
        return 2
    rng = random.Random(42)
    parts = ["["]
    for i in range(RECORDS):
        if i:
            parts.append(",")
        parts.append(json.dumps(record(rng, i), separators=(",", ":")))
    parts.append("]\n")
    text = "".join(parts)
    with open(sys.argv[1], "w", encoding="ascii") as f:
        f.write(text)
    print(f"wrote {sys.argv[1]}: {len(text)} bytes, {RECORDS} records")
    return 0


if __name__ == "__main__":
    sys.exit(main())
