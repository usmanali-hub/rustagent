#!/usr/bin/env python3
"""Equivalent Python baseline for base64-tool: stdlib `base64`, streaming.

Usage: baseline.py {encode|encode-nowrap|decode} FILE

Same shape as the Rust tool — the file is streamed in chunks and the
output goes to stdout, never loaded whole — so the comparison is codec
against codec, not I/O shape against I/O shape.

What the stdlib calls actually are, stated plainly because it decides
the result: `base64.b64encode` / `b64decode` are thin wrappers over
CPython's C `binascii` module, so the codec itself runs at C speed
with no per-byte Python work. `base64.encodebytes` (the wrapped
encoder, 76 columns) is different: CPython implements it in Python,
looping over 57-byte lines and calling `binascii.b2a_base64` per line,
so wrapped encoding pays a Python-level loop over ~1.2 million lines
for a 64 MiB file. The benchmark therefore reports wrapped and
no-wrap encode separately: wrapped is the like-for-like CLI default,
no-wrap isolates the codec.
"""

import base64
import sys

# Multiple of 57 input bytes (one 76-column line) so encodebytes chunk
# boundaries land on line boundaries; also a multiple of 3, so
# b64encode chunks never need padding mid-stream.
ENCODE_CHUNK = 57 * 4096
# Multiple of 77 (76 columns + newline) so b64decode chunks land on
# line boundaries; padding appears only in the final chunk.
DECODE_CHUNK = 77 * 4096


def encode_stream(stream, out, wrapped: bool) -> None:
    while True:
        chunk = stream.read(ENCODE_CHUNK)
        if not chunk:
            break
        if wrapped:
            out.write(base64.encodebytes(chunk))
        else:
            out.write(base64.b64encode(chunk))


def decode_stream(stream, out) -> None:
    while True:
        chunk = stream.read(DECODE_CHUNK)
        if not chunk:
            break
        # validate=False (the default) discards the line breaks.
        out.write(base64.b64decode(chunk))


def main() -> int:
    if len(sys.argv) != 3 or sys.argv[1] not in ("encode", "encode-nowrap", "decode"):
        print("usage: baseline.py {encode|encode-nowrap|decode} FILE",
              file=sys.stderr)
        return 2
    mode, name = sys.argv[1], sys.argv[2]
    out = sys.stdout.buffer
    try:
        stream = sys.stdin.buffer if name == "-" else open(name, "rb")
        with stream:
            if mode == "decode":
                decode_stream(stream, out)
            else:
                encode_stream(stream, out, wrapped=(mode == "encode"))
    except OSError as err:
        print(f"baseline.py: {name}: {err}", file=sys.stderr)
        return 1
    out.flush()
    return 0


if __name__ == "__main__":
    sys.exit(main())
