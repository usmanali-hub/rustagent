#!/usr/bin/env python3
"""Python baseline for jsonl-stats: same stats, stdlib json module.

Mirrors the Rust CLI's semantics exactly — streaming line by line,
malformed lines counted not fatal, percentiles by linear interpolation
between closest ranks, top-10 with count-desc/value-asc ordering — so
the benchmark compares implementations, not definitions. Output is
JSON in the same shape as `jsonl-stats --json`.
"""

import argparse
import json
import sys
from collections import Counter


def get_path(value, path):
    cur = value
    for seg in path:
        if isinstance(cur, dict):
            if seg not in cur:
                return None, False
            cur = cur[seg]
        elif isinstance(cur, list):
            try:
                cur = cur[int(seg)]
            except (ValueError, IndexError):
                return None, False
        else:
            return None, False
    return cur, True


def percentile(sorted_values, p):
    n = len(sorted_values)
    if n == 1:
        return sorted_values[0]
    rank = (p / 100.0) * (n - 1)
    lo = int(rank)
    hi = lo if rank == lo else lo + 1
    if lo == hi:
        return sorted_values[lo]
    return sorted_values[lo] + (sorted_values[hi] - sorted_values[lo]) * (rank - lo)


def scalar_string(value):
    if isinstance(value, str):
        return value
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, (int, float)):
        return json.dumps(value)
    return None


def main() -> int:
    parser = argparse.ArgumentParser(description="jsonl-stats Python baseline")
    parser.add_argument("file")
    parser.add_argument("--field", action="append", default=[])
    parser.add_argument("--top", action="append", default=[])
    parser.add_argument("--where", action="append", default=[])
    parser.add_argument("--json", action="store_true")  # accepted for CLI parity; output is always JSON
    args = parser.parse_args()

    filters = []
    for spec in args.where:
        key, _, expected = spec.partition("=")
        filters.append((key.split("."), expected))

    numeric = {f: {"values": [], "missing": 0, "non_numeric": 0} for f in args.field}
    tops = {t: {"counts": Counter(), "missing": 0, "non_string": 0} for t in args.top}
    total = blank = malformed = records = filtered = matched = 0

    with open(args.file, encoding="utf-8", errors="replace") as fh:
        for raw in fh:
            total += 1
            line = raw.strip()
            if not line:
                blank += 1
                continue
            try:
                rec = json.loads(line)
            except json.JSONDecodeError:
                malformed += 1
                continue
            records += 1
            ok = True
            for path, expected in filters:
                value, found = get_path(rec, path)
                if not found or scalar_string(value) != expected:
                    ok = False
                    break
            if not ok:
                filtered += 1
                continue
            matched += 1
            for field, acc in numeric.items():
                value, found = get_path(rec, field.split("."))
                if not found:
                    acc["missing"] += 1
                elif isinstance(value, (int, float)) and not isinstance(value, bool):
                    acc["values"].append(float(value))
                else:
                    acc["non_numeric"] += 1
            for field, acc in tops.items():
                value, found = get_path(rec, field.split("."))
                if not found:
                    acc["missing"] += 1
                elif isinstance(value, str):
                    acc["counts"][value] += 1
                else:
                    acc["non_string"] += 1

    fields_out = []
    for field in args.field:
        acc = numeric[field]
        values = sorted(acc["values"])
        if values:
            total_v = sum(values)
            fields_out.append({
                "field": field,
                "count": len(values),
                "min": values[0],
                "max": values[-1],
                "sum": total_v,
                "mean": total_v / len(values),
                "p50": percentile(values, 50),
                "p95": percentile(values, 95),
                "p99": percentile(values, 99),
                "missing": acc["missing"],
                "non_numeric": acc["non_numeric"],
            })
        else:
            fields_out.append({
                "field": field,
                "count": 0,
                "min": None, "max": None, "sum": None, "mean": None,
                "p50": None, "p95": None, "p99": None,
                "missing": acc["missing"],
                "non_numeric": acc["non_numeric"],
            })

    tops_out = []
    for field in args.top:
        acc = tops[field]
        ordered = sorted(acc["counts"].items(), key=lambda kv: (-kv[1], kv[0]))[:10]
        tops_out.append({
            "field": field,
            "missing": acc["missing"],
            "non_string": acc["non_string"],
            "distinct": len(acc["counts"]),
            "top": [{"value": v, "count": c} for v, c in ordered],
        })

    print(json.dumps({
        "total_lines": total,
        "blank_lines": blank,
        "malformed_lines": malformed,
        "records": records,
        "filtered_out": filtered,
        "matched": matched,
        "fields": fields_out,
        "tops": tops_out,
    }, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
