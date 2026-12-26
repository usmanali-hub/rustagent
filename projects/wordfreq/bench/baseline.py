#!/usr/bin/env python3
"""Equivalent Python baseline for wordfreq, same CLI subset and output.

Deliberately a strong baseline, not a strawman: case folding is one C
bytes.lower() over the whole input, the token scan is the C regex engine
(re.findall over bytes), counting is collections.Counter. It reads the
whole file and materializes the token list, which is the idiomatic
Python shape; wordfreq streams instead.
"""

import re
import sys
from collections import Counter

STOPWORDS = set(
    "a about above after again against all am an and any are as at be because "
    "been before being below between both but by could did do does doing down "
    "during each few for from further had has have having he her here hers "
    "herself him himself his how i if in into is it its itself me more most my "
    "myself no nor not of off on once only or other our ours ourselves out "
    "over own same she should so some such than that the their theirs them "
    "themselves then there these they this those through to too under until "
    "up very was we were what when where which while who whom why with would "
    "you your yours yourself yourselves".split()
)

STOPWORDS_B = {w.encode() for w in STOPWORDS}
TOKEN_RE = re.compile(rb"[A-Za-z0-9]+")


def main(argv) -> int:
    top = 20
    min_len = 1
    stopwords = False
    quiet = False
    path = None
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg == "--top":
            i += 1
            top = int(argv[i])
        elif arg.startswith("--top="):
            top = int(arg[len("--top="):])
        elif arg == "--min-len":
            i += 1
            min_len = int(argv[i])
        elif arg.startswith("--min-len="):
            min_len = int(arg[len("--min-len="):])
        elif arg == "--stopwords":
            stopwords = True
        elif arg == "--quiet":
            quiet = True
        elif arg == "-":
            path = None
        else:
            path = arg
        i += 1

    data = open(path, "rb").read() if path else sys.stdin.buffer.read()
    # bytes.lower() folds ASCII only, matching wordfreq's token rule.
    lowered = TOKEN_RE.findall(data.lower())
    seen = len(lowered)
    if min_len > 1:
        lowered = [t for t in lowered if len(t) >= min_len]
    if stopwords:
        lowered = [t for t in lowered if t not in STOPWORDS_B]
    counts = Counter(lowered)
    ranked = sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))
    if top > 0:
        ranked = ranked[:top]
    out = sys.stdout.buffer
    for word, count in ranked:
        out.write(b"%d\t%s\n" % (count, word))
    if not quiet:
        print(f"bytes in: {len(data)}  tokens seen: {seen}  "
              f"tokens counted: {len(lowered)}  unique: {len(counts)}",
              file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
