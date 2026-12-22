#!/usr/bin/env python3
"""Generate the seeded benchmark access log for log-stats.

200,000 lines, seed 42, byte-identical every run. Weighted path pool
(including query strings), weighted methods and statuses, lognormal
bytes and response times with a slow tail, and a deterministic
malformed line every 997 lines so the malformed path is exercised too.

Usage: gen_data.py [output_path]   (default: /tmp/log-stats-bench.log)
"""

import random
import sys

LINES = 200_000
SEED = 42

PATHS = [
    ("/", 18), ("/index.html", 10), ("/api/users", 12), ("/api/orders", 9),
    ("/api/products", 9), ("/api/search?q=shoes", 5), ("/api/search?q=hats", 3),
    ("/static/app.js", 8), ("/static/style.css", 7), ("/static/logo.png", 6),
    ("/login", 4), ("/logout", 2), ("/api/users/123", 4), ("/api/users/456", 3),
    ("/api/orders/789", 3), ("/health", 5), ("/metrics", 2), ("/favicon.ico", 4),
    ("/about", 2), ("/pricing", 2), ("/blog/hello-world", 2),
    ("/api/checkout", 3), ("/api/cart", 3), ("/images/hero.jpg", 3),
]
METHODS = [("GET", 82), ("POST", 12), ("PUT", 3), ("DELETE", 2), ("HEAD", 1)]
STATUSES = [(200, 78), (201, 3), (204, 2), (301, 2), (302, 2), (304, 3),
            (400, 2), (401, 1), (403, 1), (404, 3), (500, 2), (502, 1), (503, 1)]


def weighted(rng, pool):
    total = sum(w for _, w in pool)
    pick = rng.uniform(0, total)
    acc = 0.0
    for value, w in pool:
        acc += w
        if pick <= acc:
            return value
    return pool[-1][0]


def main() -> int:
    out_path = sys.argv[1] if len(sys.argv) > 1 else "/tmp/log-stats-bench.log"
    rng = random.Random(SEED)
    with open(out_path, "w", encoding="utf-8", newline="\n") as f:
        for i in range(LINES):
            if i % 997 == 996:
                f.write("malformed line without any structure %d\n" % i)
                continue
            ip = "203.0.113.%d" % rng.randint(1, 254)
            secs = i % 86400
            ts = "22/Dec/2026:%02d:%02d:%02d +0000" % (
                secs // 3600, (secs // 60) % 60, secs % 60)
            method = weighted(rng, METHODS)
            path = weighted(rng, PATHS)
            status = weighted(rng, STATUSES)
            if status in (204, 304):
                nbytes = "-"
            else:
                nbytes = str(int(rng.lognormvariate(7.0, 1.1)))
            rt = rng.lognormvariate(3.2, 0.9)
            if rng.random() < 0.005:  # slow tail
                rt *= rng.uniform(20, 80)
            f.write('%s - - [%s] "%s %s HTTP/1.1" %d %s %.1f\n'
                    % (ip, ts, method, path, status, nbytes, rt))
    print(f"wrote {LINES} lines to {out_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
