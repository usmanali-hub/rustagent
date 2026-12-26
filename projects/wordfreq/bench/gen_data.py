#!/usr/bin/env python3
"""Generate the seeded wordfreq benchmark corpus.

Usage: gen_data.py OUTPUT

~4M tokens sampled Zipf-style from a 20,000-word synthetic vocabulary plus
common English stopwords at high frequency, with sentence punctuation and
capitalization, so tokenization and case folding do real work. Seed 42:
byte-identical every run.
"""

import random
import sys

TOKENS = 4_000_000
VOCAB = 20_000

STOP = ("the of and a to in is you that it he was for on are as with his they "
        "i at be this have from or one had by word but not what all were we "
        "when your can said there use an each which she do how their if will "
        "up other about out many then them these so some her would make like "
        "him into time has look two more write go see number no way could "
        "people my than first water been call who oil its now find long down "
        "day did get come made may part").split()

SYL = ("ba cor de fal gor ha in ja ka lo mar nor pa quar ra sel tor un ver "
       "wil xa yor zan bri clo dra fen gil hor il jen kel lum mor nal or "
       "pel rin sol tul ur vel wen yor zel an ber cal dor el far gal har "
       "il jar kel lar mar nar ol par ral sar tar ul var wal yar zal").split()


def build_vocab(rng):
    words = set()
    while len(words) < VOCAB:
        words.add("".join(rng.choice(SYL) for _ in range(rng.randint(1, 3))))
    return sorted(words)


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: gen_data.py OUTPUT", file=sys.stderr)
        return 2
    rng = random.Random(42)
    vocab = build_vocab(rng)
    # Zipf weights over the vocabulary; stopwords get heavy extra weight.
    population = STOP + vocab
    # Stopwords land at roughly 40% of tokens; the Zipf tail still reaches
    # essentially the whole 20k vocabulary over 4M draws.
    weights = [8.0 / (i + 1) for i in range(len(STOP))] + \
              [1.0 / (i + 10) ** 0.7 for i in range(len(vocab))]
    tokens = rng.choices(population, weights=weights, k=TOKENS)

    out = []
    col = 0
    sentence_start = True
    for tok in tokens:
        if sentence_start and rng.random() < 0.8:
            tok = tok.capitalize()
        sentence_start = False
        out.append(tok)
        col += 1
        r = rng.random()
        if r < 0.06:
            out.append(". ")
            sentence_start = True
        elif r < 0.12:
            out.append(", ")
        elif col >= 12:
            out.append("\n")
            col = 0
        else:
            out.append(" ")
    text = "".join(out)
    with open(sys.argv[1], "w", encoding="ascii") as f:
        f.write(text)
    print(f"wrote {sys.argv[1]}: {len(text)} bytes, {TOKENS} tokens")
    return 0


if __name__ == "__main__":
    sys.exit(main())
