#!/usr/bin/env python3
"""Python baseline for text-chunker: the same three strategies, the same
packing and overlap rules, the same JSONL fields, stdlib only.

This is a fair equivalent, not a strawman: sentence and paragraph
boundaries are found with compiled regexes, packing is a plain loop over
units, output is json.dumps per chunk. Offsets are Python string indices
(Unicode code points), matching the Rust char offsets.

Known definitional difference from the Rust version: whitespace is
Python's str.isspace(), Rust uses char::is_whitespace (Unicode
White_Space). They differ only on exotic control characters such as
\\x1c-\\x1f, which Python counts as whitespace and Rust does not.
"""

import argparse
import json
import os
import re
import sys

ABBREVIATIONS = {
    "mr", "mrs", "ms", "dr", "prof", "sr", "jr", "st", "vs", "etc", "e.g",
    "i.e", "u.s", "u.k", "u.s.a", "approx", "fig", "no", "dept", "est",
    "inc", "ltd", "co", "jan", "feb", "mar", "apr", "jun", "jul", "aug",
    "sep", "sept", "oct", "nov", "dec",
}

# A terminator run plus closing quotes/brackets, or a blank line.
_EVENT_RE = re.compile(r"([.!?…]+)([\"'”’)\]}»]*)|\n[ \t\r]*\n")
_BLANK_LINE_RE = re.compile(r"\n[ \t\r]*\n")


def trim_span(text, start, end):
    while start < end and text[start].isspace():
        start += 1
    while end > start and text[end - 1].isspace():
        end -= 1
    return (start, end) if start < end else None


def skip_whitespace(text, i, end):
    while i < end and text[i].isspace():
        i += 1
    return i


def is_abbreviation_dot(text, dot):
    start = dot
    while start > 0 and (text[start - 1].isalnum() or text[start - 1] == "."):
        start -= 1
    if start == dot:
        return False
    token = text[start:dot].lower()
    if token in ABBREVIATIONS:
        return True
    return len(token) == 1 and text[start].isupper()


def sentence_units(text, start, end):
    units = []
    unit_start = skip_whitespace(text, start, end)
    for match in _EVENT_RE.finditer(text, start, end):
        if match.start() < unit_start:
            continue
        if match.group(1) is None:
            # Blank line ends the current sentence (headings etc.).
            span = trim_span(text, unit_start, match.start())
            if span:
                units.append(span)
            unit_start = skip_whitespace(text, match.end(), end)
            continue
        run = match.group(1)
        k = match.end()
        followed = k >= end or text[k].isspace()
        abbrev = run == "." and is_abbreviation_dot(text, match.start())
        if followed and not abbrev:
            span = trim_span(text, unit_start, k)
            if span:
                units.append(span)
            unit_start = skip_whitespace(text, k, end)
    span = trim_span(text, unit_start, end)
    if span:
        units.append(span)
    return units


def paragraph_units(text):
    units = []
    block_start = 0
    for match in _BLANK_LINE_RE.finditer(text):
        span = trim_span(text, block_start, match.start())
        if span:
            units.append(span)
        block_start = match.end()
    span = trim_span(text, block_start, len(text))
    if span:
        units.append(span)
    return units


def hard_pieces(span, chunk_size, overlap, out):
    step = chunk_size - overlap
    start = span[0]
    while True:
        end = min(start + chunk_size, span[1])
        out.append((start, end))
        if end >= span[1]:
            break
        start += step


def expand_oversized(text, units, strategy, chunk_size, overlap):
    out = []
    for unit in units:
        if unit[1] - unit[0] <= chunk_size:
            out.append(unit)
        elif strategy == "paragraph":
            for sentence in sentence_units(text, unit[0], unit[1]):
                if sentence[1] - sentence[0] <= chunk_size:
                    out.append(sentence)
                else:
                    hard_pieces(sentence, chunk_size, overlap, out)
        else:
            hard_pieces(unit, chunk_size, overlap, out)
    return out


def pack_units(units, chunk_size, overlap):
    chunks = []
    n = len(units)
    i = 0
    while i < n:
        start = units[i][0]
        j = i + 1
        while j < n and units[j][1] - start <= chunk_size:
            j += 1
        end = units[j - 1][1]
        chunks.append((start, end))
        if j >= n:
            break
        nxt = j
        if overlap > 0:
            for cand in range(i + 1, j):
                if (end - units[cand][0] <= overlap
                        and units[j][1] - units[cand][0] <= chunk_size):
                    nxt = cand
                    break
        i = nxt
    return chunks


def chunk_text(text, strategy, chunk_size, overlap):
    if chunk_size == 0:
        raise ValueError("chunk size must be at least 1")
    if overlap >= chunk_size:
        raise ValueError("overlap must be smaller than chunk size")
    if not text.strip():
        return []
    if strategy == "fixed":
        spans = []
        hard_pieces((0, len(text)), chunk_size, overlap, spans)
    elif strategy == "sentence":
        units = expand_oversized(
            text, sentence_units(text, 0, len(text)), strategy,
            chunk_size, overlap)
        spans = pack_units(units, chunk_size, overlap)
    else:
        units = expand_oversized(
            text, paragraph_units(text), strategy, chunk_size, overlap)
        spans = pack_units(units, chunk_size, overlap)
    return spans


def main() -> int:
    parser = argparse.ArgumentParser(prog="baseline.py")
    parser.add_argument("file", nargs="?", default="-")
    parser.add_argument("--strategy", default="sentence",
                        choices=["fixed", "sentence", "paragraph"])
    parser.add_argument("--chunk-size", type=int, default=1000)
    parser.add_argument("--overlap", type=int, default=100)
    parser.add_argument("--doc-id", default=None)
    args = parser.parse_args()

    if args.file == "-":
        text = sys.stdin.read()
        default_doc_id = "stdin"
    else:
        with open(args.file, encoding="utf-8") as fh:
            text = fh.read()
        default_doc_id = os.path.splitext(os.path.basename(args.file))[0]
    doc_id = args.doc_id if args.doc_id is not None else default_doc_id

    try:
        spans = chunk_text(text, args.strategy, args.chunk_size, args.overlap)
    except ValueError as exc:
        print(f"baseline.py: {exc}", file=sys.stderr)
        return 2

    out = sys.stdout.buffer
    lines = []
    for index, (start, end) in enumerate(spans):
        chunk = text[start:end]
        lines.append(json.dumps({
            "doc_id": doc_id,
            "chunk_index": index,
            "start_char": start,
            "end_char": end,
            "char_len": end - start,
            "approx_tokens": (end - start + 3) // 4,
            "strategy": args.strategy,
            "text": chunk,
        }, ensure_ascii=False))
    if lines:
        out.write(("\n".join(lines) + "\n").encode("utf-8"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
