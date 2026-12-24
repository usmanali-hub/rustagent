#!/usr/bin/env python3
"""Generate the seeded benchmark corpus: 2,000 Markdown files.

Deterministic (seed 42). Layout: 40 directories x 50 files, plus shared
assets. Each file has headings (including a duplicate), ~20 links of every
kind the checker handles (relative, anchor, external, reference, image,
URL-encoded, ../ traversal), links inside code that must be ignored, and a
known number of planted broken links:

- every 10th file: 1 missing-file link       -> 200
- every 25th file: 1 missing-anchor link     ->  80
- every 40th file: 1 undefined reference     ->  50
Total planted broken: 330 (files hitting several rules plant several).

Writes corpus/ and corpus-manifest.json next to this script. The corpus
directory is generated output, not committed.
"""

import json
import os
import random
import shutil

HERE = os.path.dirname(os.path.abspath(__file__))
CORPUS = os.path.join(HERE, "corpus")
DIRS, PER_DIR = 40, 50
WORDS = ("retrieval indexing chunking embedding vector search ranking "
         "pipeline document corpus query latency throughput cache").split()


def main():
    rng = random.Random(42)
    if os.path.isdir(CORPUS):
        shutil.rmtree(CORPUS)
    os.makedirs(os.path.join(CORPUS, "assets"))
    for name in ("diagram one.png", "logo.png"):
        with open(os.path.join(CORPUS, "assets", name), "w") as f:
            f.write("not really a png\n")
    with open(os.path.join(CORPUS, "shared guide.md"), "w") as f:
        f.write("# Shared Guide\n\n## Getting Started\n\nText.\n")

    planted = {"missing-file": 0, "missing-anchor": 0, "undefined-reference": 0}
    total_bytes = 0
    index = 0
    for d in range(DIRS):
        dirpath = os.path.join(CORPUS, f"d{d:02d}")
        os.makedirs(dirpath)
        for n in range(PER_DIR):
            index += 1
            neighbor = f"page-{(n + 1) % PER_DIR:02d}.md"
            other_dir = f"../d{(d + 1) % DIRS:02d}/page-{n:02d}.md"
            lines = [
                f"# Page {d}-{n}: Overview & Setup!",
                "",
                "## Getting Started",
                "",
                " ".join(rng.choices(WORDS, k=40)) + ".",
                "",
                f"See [the neighbor]({neighbor}#getting-started), "
                f"[another section]({other_dir}), "
                f"[the shared guide](../shared%20guide.md#getting-started) "
                f"and [this page](#page-{d}-{n}-overview--setup).",
                "",
                "## Getting Started",
                "",
                f"Duplicate heading anchor: [second](#getting-started-1). "
                f"External: [docs](https://example.com/docs/{index}) "
                f"and [mail](mailto:team@example.com).",
                "",
                f"![diagram](../assets/diagram%20one.png) "
                f"[reference link][ref-{n}] and [shortcut].",
                "",
                "```markdown",
                "[ignored in fence](gone.md)",
                "```",
                "",
                "Inline code `[ignored](also-gone.md)` here. "
                + " ".join(rng.choices(WORDS, k=30)) + ".",
                "",
            ]
            if index % 10 == 0:
                lines.append(f"[planted missing](missing-{index}.md)")
                lines.append("")
                planted["missing-file"] += 1
            if index % 25 == 0:
                lines.append(f"[planted anchor]({neighbor}#no-such-heading-{index})")
                lines.append("")
                planted["missing-anchor"] += 1
            if index % 40 == 0:
                lines.append(f"[planted ref][undefined-{index}]")
                lines.append("")
                planted["undefined-reference"] += 1
            lines.append(f"[ref-{n}]: {neighbor}")
            lines.append("[shortcut]: ../shared%20guide.md")
            lines.append("")
            content = "\n".join(lines)
            total_bytes += len(content.encode())
            with open(os.path.join(dirpath, f"page-{n:02d}.md"), "w") as f:
                f.write(content)

    manifest = {
        "files": DIRS * PER_DIR + 1,  # + shared guide.md
        "planted_broken": planted,
        "planted_total": sum(planted.values()),
        "bytes": total_bytes,
    }
    with open(os.path.join(HERE, "corpus-manifest.json"), "w") as f:
        json.dump(manifest, f, indent=2)
    print(json.dumps(manifest, indent=2))


if __name__ == "__main__":
    main()
