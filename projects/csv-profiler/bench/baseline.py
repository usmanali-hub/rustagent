#!/usr/bin/env python3
"""Python baseline for csv-profiler: same stats, stdlib csv module.

Mirrors the Rust implementation's semantics exactly — same type
classification rules, same blank-line and ragged-row handling, same
top-5 tie-break (count desc, value asc) — so run_bench.py can verify the
two outputs agree before comparing times. Emits the same JSON shape.
"""

import csv
import json
import re
import sys
from collections import Counter

INT_RE = re.compile(r"^[+-]?\d+$")
FLOAT_RE = re.compile(r"^[+-]?(\d+\.\d*|\.\d+|\d+)([eE][+-]?\d+)?$")


def classify(s):
    if INT_RE.match(s):
        return "integer"
    if FLOAT_RE.match(s) and ("." in s or "e" in s or "E" in s):
        return "float"
    if s.lower() in ("true", "false"):
        return "boolean"
    return "string"


class Column:
    def __init__(self, name):
        self.name = name
        self.empty = 0
        self.kinds = set()
        self.num_count = 0
        self.num_sum = 0.0
        self.num_min = None
        self.num_max = None
        self.freq = Counter()
        self.min_len = None
        self.max_len = None

    def add(self, value):
        if value == "":
            self.empty += 1
            return
        kind = classify(value)
        self.kinds.add(kind)
        if kind in ("integer", "float"):
            v = float(value)
            self.num_count += 1
            self.num_sum += v
            self.num_min = v if self.num_min is None else min(self.num_min, v)
            self.num_max = v if self.num_max is None else max(self.num_max, v)
        self.freq[value] += 1
        n = len(value)
        self.min_len = n if self.min_len is None else min(self.min_len, n)
        self.max_len = n if self.max_len is None else max(self.max_len, n)

    def finish(self, rows):
        k = self.kinds
        if k == {"integer"}:
            col_type = "integer"
        elif k and k <= {"integer", "float"}:
            col_type = "float"
        elif k == {"boolean"}:
            col_type = "boolean"
        elif k == {"string"} or not k:
            col_type = "string"
        else:
            col_type = "mixed"
        numeric = None
        if self.num_count:
            numeric = {
                "count": self.num_count,
                "min": self.num_min,
                "max": self.num_max,
                "mean": self.num_sum / self.num_count,
            }
        top = sorted(self.freq.items(), key=lambda kv: (-kv[1], kv[0]))[:5]
        return {
            "name": self.name,
            "rows": rows,
            "empty": self.empty,
            "empty_rate": self.empty / rows if rows else 0.0,
            "type": col_type,
            "numeric": numeric,
            "distinct": len(self.freq),
            "top": [{"value": v, "count": c} for v, c in top],
            "min_len": self.min_len,
            "max_len": self.max_len,
        }


def profile(path):
    with open(path, newline="", encoding="utf-8-sig") as fh:
        reader = csv.reader(fh)
        header = None
        blank = 0
        for rec in reader:
            if rec == [] or rec == [""]:
                blank += 1
                continue
            header = rec
            break
        if header is None:
            raise ValueError("empty input: no header row")
        cols = [Column(name) for name in header]
        ncols = len(cols)
        rows = short = long_ = 0
        for rec in reader:
            if rec == [] or rec == [""]:
                blank += 1
                continue
            rows += 1
            if len(rec) < ncols:
                short += 1
            elif len(rec) > ncols:
                long_ += 1
            for i, col in enumerate(cols):
                col.add(rec[i] if i < len(rec) else "")
    return {
        "rows": rows,
        "blank_lines": blank,
        "ragged_short": short,
        "ragged_long": long_,
        "columns": [c.finish(rows) for c in cols],
    }


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: baseline.py <file.csv> [--json]", file=sys.stderr)
        return 2
    try:
        result = profile(sys.argv[1])
    except FileNotFoundError:
        print(f"baseline.py: cannot open {sys.argv[1]}", file=sys.stderr)
        return 1
    except ValueError as e:
        print(f"baseline.py: {e}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
