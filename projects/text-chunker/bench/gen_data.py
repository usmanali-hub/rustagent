#!/usr/bin/env python3
"""Generate the deterministic ~20 MB benchmark corpus (seed 42).

Paragraphs of synthetic sentences about retrieval/ML topics, with the
shapes a real chunker meets: abbreviations (Dr., e.g.), decimals,
quoted speech, questions, headings without punctuation, an occasional
over-long sentence that forces hard splitting, and occasional Urdu /
emoji sentences so char offsets are exercised on multi-byte text.
Byte-identical every run.
"""

import random
import sys

WORDS = (
    "retrieval embedding vector index query document chunk overlap token "
    "model search ranking corpus passage encoder decoder attention "
    "training inference latency throughput cache shard replica segment "
    "filter metadata schema pipeline dataset benchmark recall precision "
    "cluster centroid distance cosine product quantizer graph neighbour "
    "context window prompt completion sampling temperature nucleus beam "
    "gradient optimizer checkpoint epoch batch loss accuracy validation"
).split()

TOPICS = (
    "vector search", "hybrid retrieval", "reranking", "chunking strategy",
    "embedding drift", "index compaction", "query rewriting",
    "evaluation harness", "token budget", "cache invalidation",
)

TARGET_BYTES = 20_000_000


def sentence(rng):
    kind = rng.random()
    if kind < 0.03:
        return (f"Dr. {rng.choice(['Smith', 'Lee', 'Khan', 'Garcia'])} "
                f"reported a {rng.uniform(0.5, 9.9):.2f} point gain, "
                f"e.g. on {rng.choice(TOPICS)}.")
    if kind < 0.05:
        return f'She asked, "Does the {rng.choice(TOPICS)} hold up at scale?"'
    if kind < 0.08:
        return f"Why does {rng.choice(TOPICS)} degrade under load?"
    n = rng.randint(6, 22)
    words = [rng.choice(WORDS) for _ in range(n)]
    words[0] = words[0].capitalize()
    return " ".join(words) + rng.choice([".", ".", ".", "!"])


def paragraph(rng, number):
    roll = rng.random()
    if roll < 0.002:
        # Over-long sentence: forces the hard-split fallback.
        words = [rng.choice(WORDS) for _ in range(420)]
        words[0] = words[0].capitalize()
        return " ".join(words) + "."
    if roll < 0.004:
        return ("یہ دستاویز بازیافت کے نظام کی وضاحت کرتی ہے۔ "
                "ہر حصہ الگ سے محفوظ کیا جاتا ہے 🚀۔ "
                "نتائج تیز اور درست ہونے چاہئیں۔")
    parts = []
    if rng.random() < 0.08:
        parts.append(f"Section {number}: {rng.choice(TOPICS).title()}")
    parts.append(" ".join(sentence(rng) for _ in range(rng.randint(3, 8))))
    return "\n\n".join(parts)


def main() -> int:
    path = sys.argv[1] if len(sys.argv) > 1 else "/tmp/text-chunker-bench.txt"
    rng = random.Random(42)
    chunks = []
    total = 0
    number = 0
    while total < TARGET_BYTES:
        para = paragraph(rng, number)
        number += 1
        encoded_len = len(para.encode("utf-8")) + 2
        chunks.append(para)
        total += encoded_len
    text = "\n\n".join(chunks) + "\n"
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(text)
    print(f"wrote {path}: {len(text.encode('utf-8'))} bytes, "
          f"{len(text)} chars, {number} paragraphs")
    return 0


if __name__ == "__main__":
    sys.exit(main())
