#!/usr/bin/env python3
"""Generate the seeded JSONL benchmark file (default: 200,000 lines).

Usage: python3 bench/gen_data.py [output_path] [line_count]

The data mimics request logs: a service name, a lognormal latency, an
HTTP status, a byte count, and a nested user object. Every 4000th line
is deliberately malformed (50 lines in 200k) so both implementations
exercise the malformed-line path. Seed is fixed at 42, so the file is
byte-identical on every run.
"""

import json
import random
import sys


def main() -> None:
    path = sys.argv[1] if len(sys.argv) > 1 else "/tmp/jsonl-stats-bench.jsonl"
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 200_000
    rng = random.Random(42)
    services = ["api", "web", "worker", "billing", "search"]
    weights = [0.42, 0.27, 0.15, 0.09, 0.07]
    tiers = ["free", "pro", "team", "enterprise"]
    statuses = [200, 201, 400, 404, 500]
    status_weights = [0.90, 0.04, 0.02, 0.03, 0.01]
    with open(path, "w", encoding="utf-8") as f:
        for i in range(n):
            if i % 4000 == 3999:
                f.write('{"broken": \n')
                continue
            rec = {
                "ts": 1766000000 + i,
                "service": rng.choices(services, weights)[0],
                "latency_ms": round(rng.lognormvariate(4.0, 0.7), 2),
                "status": rng.choices(statuses, status_weights)[0],
                "bytes": rng.randint(120, 48000),
                "user": {"id": rng.randint(1, 50000), "tier": rng.choice(tiers)},
            }
            f.write(json.dumps(rec) + "\n")
    print(f"wrote {n} lines to {path}")


if __name__ == "__main__":
    main()
