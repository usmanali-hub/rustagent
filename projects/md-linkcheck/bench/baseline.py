#!/usr/bin/env python3
"""Python baseline for md-linkcheck: the same checks, stdlib only.

Mirrors the Rust implementation rule for rule (fences, inline code,
reference links, GitHub slugs with duplicate suffixes, percent-decoding,
lexical ../ normalization) so the benchmark compares like with like and
the two outputs must agree exactly.
"""

import os
import sys


def slugify(heading):
    out = []
    for c in heading.strip():
        if c == " ":
            out.append("-")
        elif c in "-_" or c.isalnum():
            out.append(c.lower())
    return "".join(out)


def percent_decode(s):
    raw = s.encode("utf-8", "surrogateescape")
    out = bytearray()
    i = 0
    hexdigits = b"0123456789abcdefABCDEF"
    while i < len(raw):
        if raw[i:i + 1] == b"%" and i + 2 < len(raw) \
                and raw[i + 1] in hexdigits and raw[i + 2] in hexdigits:
            out.append(int(raw[i + 1:i + 3], 16))
            i += 3
        else:
            out.append(raw[i])
            i += 1
    return bytes(out).decode("utf-8", "replace")


def is_external(target):
    if target.startswith("//"):
        return True
    if not target or not target[0].isalpha() or not target[0].isascii():
        return False
    for c in target[1:]:
        if c == ":":
            return True
        if not (c.isascii() and (c.isalnum() or c in "+-.")):
            return False
    return False


def normalize_label(label):
    return " ".join(label.split()).lower()


def strip_inline_code(line):
    out = []
    i, n = 0, len(line)
    while i < n:
        if line[i] == "`":
            j = i
            while j < n and line[j] == "`":
                j += 1
            run = j - i
            k, close = j, None
            while k < n:
                if line[k] == "`":
                    m = k
                    while m < n and line[m] == "`":
                        m += 1
                    if m - k == run:
                        close = m
                        break
                    k = m
                else:
                    k += 1
            if close is not None:
                out.append(" ")
                i = close
            else:
                out.append(line[i:j])
                i = j
        else:
            out.append(line[i])
            i += 1
    return "".join(out)


def fence_marker(line):
    trimmed = line.lstrip(" ")
    if len(line) - len(trimmed) > 3 or not trimmed or trimmed[0] not in "`~":
        return None
    ch = trimmed[0]
    run = 0
    while run < len(trimmed) and trimmed[run] == ch:
        run += 1
    if run < 3:
        return None
    return ch, run, trimmed[run:].strip() == ""


def is_indented_code(line):
    return line.startswith("    ") or line.startswith("\t")


def atx_heading(line):
    trimmed = line.lstrip(" ")
    if len(line) - len(trimmed) > 3:
        return None
    hashes = 0
    while hashes < len(trimmed) and trimmed[hashes] == "#":
        hashes += 1
    if hashes == 0 or hashes > 6:
        return None
    rest = trimmed[hashes:]
    if rest and rest[0] not in " \t":
        return None
    text = rest.strip()
    stripped = text.rstrip("#")
    if len(stripped) < len(text) and (not stripped or stripped.endswith(" ")):
        text = stripped.rstrip()
    return text


def is_setext_underline(line):
    trimmed = line.lstrip(" ")
    if len(line) - len(trimmed) > 3:
        return False
    t = trimmed.rstrip()
    return bool(t) and (all(c == "=" for c in t) or all(c == "-" for c in t))


def reference_def(line):
    trimmed = line.lstrip(" ")
    if len(line) - len(trimmed) > 3 or not trimmed.startswith("["):
        return None
    close = trimmed.find("]:")
    if close < 0:
        return None
    label = trimmed[1:close]
    if not label or label.startswith("^"):
        return None
    rest = trimmed[close + 2:].lstrip()
    if not rest:
        return None
    if rest.startswith("<"):
        end = rest.find(">")
        if end < 0:
            return None
        target = rest[1:end]
    else:
        target = rest.split()[0]
    return normalize_label(label), target


def content_lines(text):
    raw = text.splitlines()
    start = 0
    if raw and raw[0].rstrip() == "---":
        for idx in range(1, len(raw)):
            if raw[idx].rstrip() in ("---", "..."):
                start = idx + 1
                break
    out = []
    fence = None
    for idx in range(start, len(raw)):
        line = raw[idx].rstrip("\r")
        if fence is not None:
            marker = fence_marker(line)
            if marker and marker[0] == fence[0] and marker[1] >= fence[1] and marker[2]:
                fence = None
        else:
            marker = fence_marker(line)
            if marker:
                fence = (marker[0], marker[1])
            else:
                out.append((idx + 1, line))
    return out


def heading_slugs(text):
    slugs = set()
    counts = {}
    prev = None

    def push(heading):
        cleaned = []
        i, n = 0, len(heading)
        while i < n:
            c = heading[i]
            if c == "<":
                end = heading.find(">", i)
                i = n if end < 0 else end + 1
            elif c in "[]!":
                i += 1
            elif c == "(":
                depth = 1
                i += 1
                while i < n and depth:
                    if heading[i] == "(":
                        depth += 1
                    elif heading[i] == ")":
                        depth -= 1
                    i += 1
            else:
                cleaned.append(c)
                i += 1
        base = slugify("".join(cleaned))
        count = counts.get(base, 0)
        slugs.add(base if count == 0 else f"{base}-{count}")
        counts[base] = count + 1

    for _, line in content_lines(text):
        if is_indented_code(line):
            prev = None
            continue
        heading = atx_heading(line)
        if heading is not None:
            push(heading)
            prev = None
            continue
        if is_setext_underline(line):
            if prev is not None and prev.strip() and reference_def(prev.strip()) is None:
                push(prev.strip())
            prev = None
            continue
        prev = line if line.strip() else None
    return slugs


def parse_inline_target(inside):
    t = inside.strip()
    if t.startswith("<"):
        end = t.find(">")
        if end >= 0:
            return t[1:end]
    out = []
    i = 0
    while i < len(t):
        c = t[i]
        if c == "\\" and i + 1 < len(t):
            out.append(t[i + 1])
            i += 2
        elif c.isspace():
            break
        else:
            out.append(c)
            i += 1
    return "".join(out)


def extract_from_line(line, line_no, out):
    i, n = 0, len(line)
    while i < n:
        if line[i] == "\\":
            i += 2
            continue
        if line[i] != "[":
            i += 1
            continue
        depth, j = 1, i + 1
        while j < n and depth:
            if line[j] == "\\":
                j += 1
            elif line[j] == "[":
                depth += 1
            elif line[j] == "]":
                depth -= 1
            j += 1
        if depth:
            break
        text = line[i + 1:j - 1]
        if text.startswith("^"):
            i = j
            continue
        if j < n and line[j] == "(":
            depth, k = 1, j + 1
            while k < n and depth:
                if line[k] == "\\":
                    k += 1
                elif line[k] == "(":
                    depth += 1
                elif line[k] == ")":
                    depth -= 1
                k += 1
            if depth:
                break
            out.append((line_no, "inline", parse_inline_target(line[j + 1:k - 1])))
            i = k
        elif j < n and line[j] == "[":
            close = line.find("]", j + 1)
            if close >= 0:
                label = line[j + 1:close] or text
                out.append((line_no, "reference", normalize_label(label)))
                i = close + 1
            else:
                i = j
        elif j < n and line[j] == ":":
            i = j
        else:
            if text.strip():
                out.append((line_no, "shortcut", normalize_label(text)))
            i = j


def is_markdown(path):
    return os.path.splitext(path)[1].lower() in (".md", ".markdown")


def collect(paths):
    files = []
    for path in paths:
        if os.path.isfile(path):
            files.append(path)
        elif os.path.isdir(path):
            for root, dirs, names in os.walk(path):
                dirs[:] = sorted(d for d in dirs
                                   if d not in (".git", "target", "node_modules"))
                for name in sorted(names):
                    full = os.path.join(root, name)
                    if is_markdown(full):
                        files.append(full)
        else:
            raise FileNotFoundError(path)
    return sorted(set(files))


def normalize_path(path):
    out = []
    absolute = path.startswith("/")
    for comp in path.split("/"):
        if comp in ("", "."):
            continue
        if comp == "..":
            if out and out[-1] != "..":
                out.pop()
            elif not absolute:
                out.append("..")
        else:
            out.append(comp)
    joined = "/".join(out)
    return "/" + joined if absolute else (joined or ".")


def is_line_anchor(a):
    if not a.startswith("L"):
        return False
    parts = a[1:].split("-L", 1)
    if not parts[0].isdigit():
        return False
    return len(parts) == 1 or parts[1].isdigit()


class Checker:
    def __init__(self):
        self.slug_cache = {}

    def slugs_for(self, path):
        if path not in self.slug_cache:
            try:
                with open(path, encoding="utf-8", errors="replace") as f:
                    self.slug_cache[path] = heading_slugs(f.read())
            except OSError:
                self.slug_cache[path] = set()
        return self.slug_cache[path]

    def check_target(self, source, target):
        if not target or is_external(target):
            return None
        path_part, _, anchor = target.partition("#")
        path_part = path_part.split("?")[0]
        decoded_path = percent_decode(path_part)
        decoded_anchor = percent_decode(anchor)
        if not decoded_path:
            if not decoded_anchor:
                return None
            return None if decoded_anchor in self.slugs_for(source) else "missing-anchor"
        if os.path.isabs(decoded_path):
            resolved = normalize_path(decoded_path)
        else:
            base = os.path.dirname(source) or "."
            resolved = normalize_path(base + "/" + decoded_path)
        if not os.path.exists(resolved):
            return "missing-file"
        if not decoded_anchor:
            return None
        if os.path.isfile(resolved) and is_markdown(resolved):
            return None if decoded_anchor in self.slugs_for(resolved) else "missing-anchor"
        return None if is_line_anchor(decoded_anchor) else "missing-anchor"


def check_paths(paths):
    files = collect(paths)
    checker = Checker()
    links = 0
    broken = []
    for path in files:
        with open(path, encoding="utf-8", errors="replace") as f:
            text = f.read()
        defs = {}
        found = []
        for line_no, line in content_lines(text):
            if is_indented_code(line):
                continue
            definition = reference_def(line)
            if definition:
                defs.setdefault(definition[0], (definition[1], line_no))
                continue
            extract_from_line(strip_inline_code(line), line_no, found)
        for target, line_no in defs.values():
            links += 1
            reason = checker.check_target(path, target)
            if reason:
                broken.append((path, line_no, target, reason))
        for line_no, kind, value in found:
            if kind == "inline":
                links += 1
                reason = checker.check_target(path, value)
                if reason:
                    broken.append((path, line_no, value, reason))
            elif kind == "reference":
                links += 1
                if value not in defs:
                    broken.append((path, line_no, f"[{value}]", "undefined-reference"))
            elif value in defs:
                links += 1
    broken.sort()
    return files, links, broken


def main(argv):
    paths = argv[1:] or ["."]
    try:
        files, links, broken = check_paths(paths)
    except OSError as e:
        print(f"md-linkcheck: {e}", file=sys.stderr)
        return 2
    for path, line_no, target, reason in broken:
        print(f"{path}:{line_no}: {target} ({reason})")
    print(f"checked {len(files)} files, {links} links, {len(broken)} broken")
    return 1 if broken else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
