#!/usr/bin/env python3
"""Equivalent Python baseline for json-flatten, same CLI subset and output.

Deliberately a strong baseline, not a strawman: parsing is the C scanner
behind json.load, string re-encoding is json.encoder.encode_basestring
(the C encoder json.dumps itself uses, without rebuilding a JSONEncoder
per string), key escaping is a C str.translate with an isidentifier()
fast path for the common case of keys that need no escaping, and output
lines are accumulated in a list and joined once. The flatten walk itself
is recursive Python — that is the idiomatic shape, and the part with no
C shortcut.

Two hooks keep the semantics identical to the Rust tool:
parse_int/parse_float wrap numbers in a RawNum (a str subclass) so the
literal text from the input (1.0, 1e2, -0, big integers) is preserved
instead of being normalized through int/float. That costs a Python call
per number, which is the price of the same output.

Known divergence, outside the benchmark corpus: json.load builds a dict,
so duplicate keys collapse to the last value, where json-flatten emits
every occurrence in order. Deep nesting is bounded by Python's recursion
limit (and the C scanner's own limit) rather than the Rust tool's 512.
"""

import json
import sys
from json.encoder import encode_basestring


class RawNum(str):
    """A JSON number's literal text, distinguishable from a JSON string."""


# Key escaping identical to the Rust tool: \ . = and control characters.
_KEY_TABLE = {0x5C: "\\\\", 0x2E: "\\.", 0x3D: "\\=",
              0x0A: "\\n", 0x0D: "\\r", 0x09: "\\t"}
_KEY_TABLE.update({c: "\\u%04x" % c for c in range(0x20) if c not in _KEY_TABLE})


def main(argv) -> int:
    quiet = False
    path = None
    out_path = None
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg == "--stats":
            quiet = False
        elif arg == "--quiet":
            quiet = True
        elif arg == "-o":
            i += 1
            out_path = argv[i]
        elif arg == "-":
            path = None
        else:
            path = arg
        i += 1

    data = open(path, "rb").read() if path else sys.stdin.buffer.read()
    doc = json.loads(data, parse_int=RawNum, parse_float=RawNum)

    lines = []
    append = lines.append
    dumps = encode_basestring
    translate = str.translate
    join_parts = ".".join
    parts = []
    # leaves, max_depth, objects, arrays, strings, numbers, bools, nulls
    c = [0, 0, 0, 0, 0, 0, 0, 0]

    def walk(value, depth):
        if depth > c[1]:
            c[1] = depth
        t = type(value)
        if t is dict:
            c[2] += 1
            if not value:
                c[0] += 1
                append(join_parts(parts) + "={}" if parts else "{}")
                return
            for key, child in value.items():
                # Identifier keys contain no character that needs escaping.
                parts.append(key if key.isidentifier()
                             else translate(key, _KEY_TABLE))
                walk(child, depth + 1)
                parts.pop()
        elif t is list:
            c[3] += 1
            if not value:
                c[0] += 1
                append(join_parts(parts) + "=[]" if parts else "[]")
                return
            for index, child in enumerate(value):
                parts.append(str(index))
                walk(child, depth + 1)
                parts.pop()
        elif t is RawNum:
            c[5] += 1
            c[0] += 1
            append(join_parts(parts) + "=" + value if parts else value)
        elif t is str:
            c[4] += 1
            c[0] += 1
            text = dumps(value)
            append(join_parts(parts) + "=" + text if parts else text)
        elif t is bool:
            c[6] += 1
            c[0] += 1
            text = "true" if value else "false"
            append(join_parts(parts) + "=" + text if parts else text)
        else:  # None
            c[7] += 1
            c[0] += 1
            append(join_parts(parts) + "=null" if parts else "null")

    walk(doc, 1)
    text = "\n".join(lines) + "\n"
    if out_path:
        with open(out_path, "wb") as f:
            f.write(text.encode("utf-8"))
    else:
        sys.stdout.buffer.write(text.encode("utf-8"))
    if not quiet:
        print(f"bytes in: {len(data)}  leaves: {c[0]}  "
              f"max depth: {c[1]}  objects: {c[2]}  "
              f"arrays: {c[3]}  strings: {c[4]}  "
              f"numbers: {c[5]}  bools: {c[6]}  "
              f"nulls: {c[7]}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
