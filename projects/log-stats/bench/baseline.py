#!/usr/bin/env python3
"""Python baseline for log-stats: same stats, stdlib only.

Mirrors the Rust implementation's semantics exactly — same line
format, same malformed rules, same 1 ms latency histogram with the
10 s overflow bucket, same nearest-rank percentiles, same top-path
tie-break (count desc, path asc) — so run_bench.py can verify the two
outputs agree before comparing times. Emits the same JSON shape with
--json, otherwise a short human summary.

Usage: baseline.py <access.log> [--json] [--top N]
"""

import json
import math
import re
import sys
from collections import Counter

CAP_MS = 10_000

LINE_RE = re.compile(
    r"^([A-Za-z0-9.:]+) \S+ \S+ \[[^\]]+\] "
    r'"([A-Z]+) (/[^ ]*) HTTP/[^" ]+" '
    r"(\d{3}) (-|\d+) (\S+)\s*$"
)


def parse(line):
    m = LINE_RE.match(line.rstrip("\r\n"))
    if not m:
        return None
    ip, method, path, status_s, bytes_s, rt_s = m.groups()
    status = int(status_s)
    if not 100 <= status <= 599:
        return None
    try:
        rt = float(rt_s)
    except ValueError:
        return None
    if not math.isfinite(rt) or rt < 0:
        return None
    nbytes = 0 if bytes_s == "-" else int(bytes_s)
    return method, path, status, nbytes, rt


def analyze(path):
    total = requests = malformed = 0
    classes = [0] * 5
    bytes_total = 0
    lat_count = 0
    lat_sum = 0.0
    lat_min = None
    lat_max = None
    hist = [0] * (CAP_MS + 1)
    paths = Counter()
    methods = Counter()
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            total += 1
            parsed = parse(line)
            if parsed is None:
                malformed += 1
                continue
            method, req_path, status, nbytes, rt = parsed
            requests += 1
            classes[status // 100 - 1] += 1
            bytes_total += nbytes
            lat_count += 1
            lat_sum += rt
            lat_min = rt if lat_min is None else min(lat_min, rt)
            lat_max = rt if lat_max is None else max(lat_max, rt)
            hist[CAP_MS if rt >= CAP_MS else int(rt)] += 1
            paths[req_path] += 1
            methods[method] += 1
    return {
        "total": total, "requests": requests, "malformed": malformed,
        "classes": classes, "bytes_total": bytes_total,
        "lat_count": lat_count, "lat_sum": lat_sum,
        "lat_min": lat_min, "lat_max": lat_max, "hist": hist,
        "paths": paths, "methods": methods,
    }


def percentile(r, p):
    if r["lat_count"] == 0:
        return None
    rank = max(1, min(r["lat_count"], math.ceil(p / 100.0 * r["lat_count"])))
    seen = 0
    for bucket, count in enumerate(r["hist"]):
        seen += count
        if seen >= rank:
            return float(bucket)
    return float(CAP_MS)


def to_json(r, top):
    req = r["requests"]
    top_paths = sorted(r["paths"].items(), key=lambda kv: (-kv[1], kv[0]))[:top]
    return {
        "total_lines": r["total"],
        "requests": req,
        "malformed": r["malformed"],
        "status_classes": {
            "1xx": r["classes"][0], "2xx": r["classes"][1],
            "3xx": r["classes"][2], "4xx": r["classes"][3],
            "5xx": r["classes"][4],
        },
        "error_rate": (r["classes"][4] / req) if req else None,
        "client_error_rate": (r["classes"][3] / req) if req else None,
        "bytes_total": r["bytes_total"],
        "latency_ms": {
            "count": r["lat_count"],
            "mean": (r["lat_sum"] / r["lat_count"]) if r["lat_count"] else None,
            "min": r["lat_min"],
            "max": r["lat_max"],
            "p50": percentile(r, 50.0),
            "p95": percentile(r, 95.0),
            "p99": percentile(r, 99.0),
        },
        "methods": dict(sorted(r["methods"].items())),
        "top_paths": [{"path": p, "count": c} for p, c in top_paths],
    }


def main() -> int:
    args = sys.argv[1:]
    json_out = "--json" in args
    top = 10
    if "--top" in args:
        i = args.index("--top")
        top = int(args[i + 1])
        del args[i:i + 2]
    args = [a for a in args if a != "--json"]
    if len(args) != 1:
        print("usage: baseline.py <access.log> [--json] [--top N]", file=sys.stderr)
        return 2
    report = analyze(args[0])
    data = to_json(report, top)
    if json_out:
        print(json.dumps(data))
    else:
        print(f"lines: {data['total_lines']} (requests {data['requests']}, "
              f"malformed {data['malformed']})")
        print(f"status: {data['status_classes']}")
        print(f"bytes total: {data['bytes_total']}")
        print(f"latency ms: {data['latency_ms']}")
        for entry in data["top_paths"]:
            print(f"  {entry['count']:>8}  {entry['path']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
