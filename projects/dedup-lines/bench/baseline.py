#!/usr/bin/env python3
"""Python baseline for dedup-lines: same semantics, stdlib only.

Byte-oriented like the Rust tool: lines split on b"\\n", a b"\\r" before it
is terminator not content, invalid UTF-8 passes through, final line
without newline counts, output is each unique line's original bytes plus
b"\\n". --ignore-case folds ASCII only (bytes.lower), --trim trims and
collapses space/tab runs, --count prefixes "<count>\\t" at EOF in
first-occurrence order. Stats go to stderr in the same format, so
run_bench.py can require byte-identical stdout AND stderr.

Usage: baseline.py [INPUT] [-o OUTPUT] [--count] [--ignore-case]
                   [--trim] [--quiet]
"""

import re
import sys

WS_RUN = re.compile(rb"[ \t]+")


def normalize(line: bytes, ignore_case: bool, trim: bool) -> bytes:
    if trim:
        line = WS_RUN.sub(b" ", line.strip(b" \t"))
    if ignore_case:
        line = line.lower()
    return line


def main(argv) -> int:
    input_path = None
    output_path = None
    count = ignore_case = trim = quiet = False
    it = iter(argv)
    for arg in it:
        if arg == "--count":
            count = True
        elif arg == "--ignore-case":
            ignore_case = True
        elif arg == "--trim":
            trim = True
        elif arg == "--quiet":
            quiet = True
        elif arg == "-o":
            output_path = next(it, None)
            if output_path is None:
                print("baseline.py: -o needs an output path", file=sys.stderr)
                return 2
        elif arg.startswith("-") and arg != "-":
            print(f"baseline.py: unknown option `{arg}`", file=sys.stderr)
            return 2
        elif input_path is None:
            input_path = arg
        else:
            print(f"baseline.py: unexpected extra argument `{arg}`", file=sys.stderr)
            return 2

    fin = sys.stdin.buffer if input_path in (None, "-") else open(input_path, "rb")
    fout = sys.stdout.buffer if output_path is None else open(output_path, "wb")

    lines_in = unique = duplicates = bytes_in = bytes_out = 0
    counts = {}  # comparison key -> count
    order = []   # count mode: original lines in first-occurrence order

    for raw in fin:
        lines_in += 1
        bytes_in += len(raw)
        line = raw
        if line.endswith(b"\n"):
            line = line[:-1]
            if line.endswith(b"\r"):
                line = line[:-1]
        key = normalize(line, ignore_case, trim) if (ignore_case or trim) else line
        if key in counts:
            counts[key] += 1
            duplicates += 1
            continue
        counts[key] = 1
        unique += 1
        if count:
            order.append(line)
        else:
            fout.write(line + b"\n")
            bytes_out += len(line) + 1

    if count:
        for original in order:
            key = (normalize(original, ignore_case, trim)
                   if (ignore_case or trim) else original)
            prefix = str(counts[key]).encode() + b"\t"
            fout.write(prefix + original + b"\n")
            bytes_out += len(prefix) + len(original) + 1

    fout.flush()
    if not quiet:
        print(f"lines in: {lines_in}  unique: {unique}  "
              f"duplicates removed: {duplicates}  bytes in: {bytes_in}  "
              f"bytes out: {bytes_out}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
