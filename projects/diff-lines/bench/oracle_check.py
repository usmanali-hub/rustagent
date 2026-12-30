#!/usr/bin/env python3
"""Correctness oracle: diff-lines vs system `diff -u --minimal`.

The equivalence checked is deliberately not byte-identical output
(hunk merging and tie-breaking among equally short scripts may
differ). For every generated case, both outputs must:

  1. reconstruct file B exactly when applied to file A (unified-diff
     application, including the "\\ No newline at end of file" marker),
  2. carry the same edit count (added + deleted lines) — ours is
     minimal on these small inputs, and --minimal makes GNU diff's
     count the minimum too, so the counts must agree,
  3. agree on the exit code (0 identical, 1 differ).

Cases are generated with a fixed seed: small alphabets (heavy line
repetition, ambiguous scripts), empty files, identical files, missing
final newlines, lines that look like diff syntax, and context widths
0/1/3/5. Corpus files live in /tmp, never in the repo.

Prerequisite: cargo build --release
"""

import os
import random
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
RUST_BIN = os.path.join(PROJECT, "target", "release", "diff-lines")
FILE_A = "/tmp/diff-lines-oracle-a.txt"
FILE_B = "/tmp/diff-lines-oracle-b.txt"
HUNK_RE = re.compile(rb"@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")


def split_lines(data: bytes):
    lines, start = [], 0
    for i, byte in enumerate(data):
        if byte == 0x0A:
            lines.append(data[start:i + 1])
            start = i + 1
    if start < len(data):
        lines.append(data[start:])
    return lines


def apply_unified(a_data: bytes, diff_output: bytes):
    """Apply a unified diff to a_data; return (reconstructed, edits).

    Raises ValueError on any structural inconsistency (context or
    deleted lines not matching A, hunk counts not adding up).
    """
    if not diff_output:
        return a_data, 0
    a_lines = split_lines(a_data)
    out_chunks = []          # list of bytearray, marker may trim the last
    a_pos = 0                # next unconsumed line of A (0-based)
    edits = 0
    in_hunk = False
    hunk_a_left = hunk_b_left = 0
    last_was_output = False  # previous diff line appended to the output

    def copy_a_until(index):
        nonlocal a_pos
        while a_pos < index:
            out_chunks.append(bytearray(a_lines[a_pos]))
            a_pos += 1

    for raw in split_lines(diff_output):
        if raw.startswith(b"@@ "):
            match = HUNK_RE.match(raw)
            if not match:
                raise ValueError(f"bad hunk header: {raw!r}")
            a_start = int(match.group(1))
            a_count = int(match.group(2)) if match.group(2) else 1
            b_count = int(match.group(4)) if match.group(4) else 1
            # A zero count names the line before the hunk.
            a_index = a_start - 1 if a_count > 0 else a_start
            if a_index < a_pos:
                raise ValueError("hunks overlap or go backwards")
            copy_a_until(a_index)
            in_hunk = True
            hunk_a_left, hunk_b_left = a_count, b_count
            continue
        if not in_hunk:
            continue  # --- / +++ headers
        if raw.startswith(b"\\"):
            # "\ No newline at end of file": the previous line has no
            # trailing newline in the real file. After a context or
            # inserted line that trims the output; after a deleted
            # line it describes file A only and changes nothing.
            if last_was_output and out_chunks \
                    and out_chunks[-1].endswith(b"\n"):
                del out_chunks[-1][-1:]
            continue
        prefix, content = raw[:1], raw[1:]
        if prefix in (b" ", b"-"):
            if a_pos >= len(a_lines):
                raise ValueError("diff consumes past end of A")
            expected = a_lines[a_pos]
            if not expected.endswith(b"\n"):
                expected = expected + b"\n"
            if content != expected:
                raise ValueError(
                    f"context/delete mismatch at A line {a_pos + 1}: "
                    f"diff has {content!r}, A has {expected!r}")
            a_pos += 1
            hunk_a_left -= 1
        last_was_output = prefix in (b" ", b"+")
        if last_was_output:
            out_chunks.append(bytearray(content))
            hunk_b_left -= 1
        if prefix in (b"-", b"+"):
            edits += 1
        elif prefix != b" ":
            raise ValueError(f"bad diff line: {raw!r}")
        if hunk_a_left < 0 or hunk_b_left < 0:
            raise ValueError("hunk body exceeds header counts")
    copy_a_until(len(a_lines))
    return b"".join(bytes(chunk) for chunk in out_chunks), edits


def random_file(rng, alphabet, max_lines):
    count = rng.randint(0, max_lines)
    parts = []
    for i in range(count):
        parts.append(rng.choice(alphabet))
        if i + 1 < count or rng.random() < 0.75:
            parts.append(b"\n")
    return b"".join(parts)


def gen_cases(rng):
    alphabet = [b"alpha", b"beta", b"gamma", b"", b"-minus", b"+plus",
                b"@@ hunk", b"--- header", b" space", b"delta"]
    cases = []
    for _ in range(400):
        cases.append((random_file(rng, alphabet, 40),
                      random_file(rng, alphabet, 40)))
    for _ in range(150):
        # B derived from A by random edits, like a real change.
        a_data = random_file(rng, alphabet, 60)
        b_lines = split_lines(a_data)
        for _ in range(rng.randint(0, 15)):
            action = rng.randrange(3)
            if action == 0 and b_lines:
                b_lines.pop(rng.randrange(len(b_lines)))
            elif action == 1:
                b_lines.insert(rng.randrange(len(b_lines) + 1),
                               rng.choice(alphabet) + b"\n")
            elif b_lines:
                b_lines[rng.randrange(len(b_lines))] = \
                    rng.choice(alphabet) + b"\n"
        cases.append((a_data, b"".join(b_lines)))
    cases += [(b"", b""), (b"", b"x\n"), (b"x\n", b""),
              (b"same\n", b"same\n"), (b"no newline", b"no newline\n"),
              (b"a\nb", b"a\nc"), (b"\n\n\n", b"\n")]
    return cases


def main() -> int:
    if not os.path.exists(RUST_BIN):
        print(f"release binary not found at {RUST_BIN}; "
              "run cargo build --release", file=sys.stderr)
        return 1
    rng = random.Random(20261230)
    cases = gen_cases(rng)
    contexts = [3, 3, 3, 0, 1, 5]
    for idx, (a_data, b_data) in enumerate(cases):
        context = contexts[idx % len(contexts)]
        with open(FILE_A, "wb") as fh:
            fh.write(a_data)
        with open(FILE_B, "wb") as fh:
            fh.write(b_data)
        rust = subprocess.run(
            [RUST_BIN, "-U", str(context), "--label", "a", "--label", "b",
             FILE_A, FILE_B], capture_output=True)
        gnu = subprocess.run(
            ["diff", "-u", "--minimal", f"-U{context}",
             "--label", "a", "--label", "b", FILE_A, FILE_B],
            capture_output=True)
        expected_code = 0 if a_data == b_data else 1
        problems = []
        if rust.returncode != expected_code:
            problems.append(f"rust exit {rust.returncode}, "
                            f"expected {expected_code}")
        if gnu.returncode != expected_code:
            problems.append(f"gnu exit {gnu.returncode}, "
                            f"expected {expected_code}")
        try:
            rust_rebuilt, rust_edits = apply_unified(a_data, rust.stdout)
            if rust_rebuilt != b_data:
                problems.append("rust diff does not reconstruct B")
        except ValueError as exc:
            rust_edits = None
            problems.append(f"rust diff unapplyable: {exc}")
        try:
            gnu_rebuilt, gnu_edits = apply_unified(a_data, gnu.stdout)
            if gnu_rebuilt != b_data:
                problems.append("gnu diff does not reconstruct B")
        except ValueError as exc:
            gnu_edits = None
            problems.append(f"gnu diff unapplyable: {exc}")
        if rust_edits is not None and gnu_edits is not None \
                and rust_edits != gnu_edits:
            problems.append(f"edit counts differ: rust {rust_edits}, "
                            f"gnu --minimal {gnu_edits}")
        if problems:
            print(f"case {idx} (context {context}) FAILED: "
                  + "; ".join(problems))
            print(f"  A={a_data!r}\n  B={b_data!r}")
            print(f"  rust out={rust.stdout!r}\n  gnu out={gnu.stdout!r}")
            return 1
    print(f"oracle: {len(cases)} cases vs diff -u --minimal "
          f"(contexts 0/1/3/5): both reconstruct B exactly, "
          f"edit counts equal, exit codes agree — 0 failures")
    return 0


if __name__ == "__main__":
    sys.exit(main())
