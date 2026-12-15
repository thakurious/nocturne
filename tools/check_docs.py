#!/usr/bin/env python3
"""Check the documentation against the engine source. Standard library only.

Run from the workspace root:
    python3 -I tools/check_docs.py

Checks:
  1. Every `name` in the first column of a table under a heading containing "types and functions"
     or "entry points" exists as a public item in the owning crate's src/ tree.
  2. Every backticked path starting with crates/, docs/ or assets/ exists.
  3. Every fenced code block followed by a line "Source: <path>" appears line for line in that file.
"""

import glob
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def discover_crates():
    """Return {crate_name: rel_dir} for every workspace member crate."""
    patterns = [
        os.path.join(ROOT, "engine", "crates", "*", "Cargo.toml"),
        os.path.join(ROOT, "engine", "samples", "Cargo.toml"),
        os.path.join(ROOT, "games", "*", "crates", "*", "Cargo.toml"),
        os.path.join(ROOT, "tools", "lab", "Cargo.toml"),
        os.path.join(ROOT, "tools", "cli", "Cargo.toml"),
    ]
    found = {}
    name_re = re.compile(r'^\s*name\s*=\s*"([^"]+)"', re.M)
    for pat in patterns:
        for toml_path in sorted(glob.glob(pat)):
            try:
                txt = open(toml_path, "r", encoding="utf-8", errors="replace").read()
            except OSError:
                continue
            m = name_re.search(txt)
            if m:
                rel_dir = os.path.relpath(os.path.dirname(toml_path), ROOT)
                found[m.group(1)] = rel_dir
    return found


CRATE_DIRS = discover_crates()
CRATES = sorted(CRATE_DIRS.keys())
DIR_TO_CRATE = {d: c for c, d in CRATE_DIRS.items()}

DOC_FILES = ["AGENTS.md", "docs/ENGINE_GUIDE.md"] + sorted(
    os.path.join(d, "README.md")
    for d in CRATE_DIRS.values()
    if os.path.exists(os.path.join(ROOT, d, "README.md"))
)

ITEM_RE = re.compile(r"\bpub\s+(?:fn|struct|enum|trait|const|type)\s+([A-Za-z_][A-Za-z0-9_]*)\b")


def crate_sources(crate):
    src = os.path.join(ROOT, CRATE_DIRS[crate], "src")
    files = []
    for dirpath, _dirnames, filenames in os.walk(src):
        for fn in sorted(filenames):
            if fn.endswith(".rs"):
                files.append(os.path.join(dirpath, fn))
    return files


def crate_items(crate, cache):
    if crate not in cache:
        names = set()
        for path in crate_sources(crate):
            try:
                with open(path, "r", encoding="utf-8", errors="replace") as f:
                    for m in ITEM_RE.finditer(f.read()):
                        names.add(m.group(1))
            except OSError:
                pass
        cache[crate] = names
    return cache[crate]


def crate_for(readme_crate, headings):
    if readme_crate:
        for h in reversed(headings):
            if readme_crate in h:
                return readme_crate
        return readme_crate
    for h in reversed(headings):
        for crate in CRATES:
            if re.search(r"(?<![A-Za-z0-9_])" + re.escape(crate) + r"(?![A-Za-z0-9_])", h):
                return crate
    return None


def clean_table_name(span):
    name = span.strip()
    if "(" in name:
        name = name.split("(", 1)[0]
    if "::" in name:
        name = name.rsplit("::", 1)[1]
    name = name.strip().rstrip("!")
    return name


def check_tables(rel, lines, failures, cache, counts):
    readme_crate = None
    if os.path.basename(rel) == "README.md":
        readme_crate = DIR_TO_CRATE.get(os.path.dirname(rel))

    headings = []
    in_fence = False
    i = 0
    while i < len(lines):
        line = lines[i]
        stripped = line.strip()
        if stripped.startswith("```"):
            in_fence = not in_fence
            i += 1
            continue
        if in_fence:
            i += 1
            continue
        m = re.match(r"^(#{1,6})\s+(.*)$", line)
        if m:
            level = len(m.group(1))
            headings = [(lv, txt) for (lv, txt) in headings if lv < level]
            headings.append((level, m.group(2).strip()))
            i += 1
            continue
        # A table starts with a pipe row followed by a separator row.
        if "|" in line and i + 1 < len(lines) and re.match(r"^\s*\|?[\s:|-]*-[\s:|-]*\|?\s*$", lines[i + 1]):
            chain = [h for _, h in headings]
            key = " ".join(chain).lower()
            if "types and functions" in key or "entry points" in key:
                crate = crate_for(readme_crate, chain)
                if crate is None:
                    failures.append(f"{rel}:{i + 1}: table under a checked heading has no owning crate in its headings")
                else:
                    items = crate_items(crate, cache)
                    row = i + 2
                    while row < len(lines) and "|" in lines[row] and lines[row].strip():
                        cells = lines[row].split("|")
                        if cells and cells[0].strip() == "" and len(cells) > 1:
                            cells = cells[1:]
                        if not cells:
                            row += 1
                            continue
                        first = cells[0]
                        spans = re.findall(r"`([^`]+)`", first)
                        if not spans:
                            failures.append(f"{rel}:{row + 1}: first column has no backticked name: {first.strip()}")
                        for span in spans:
                            counts["items"] += 1
                            name = clean_table_name(span)
                            if not name or not re.match(r"^[A-Za-z_][A-Za-z0-9_]*$", name):
                                failures.append(f"{rel}:{row + 1}: cannot parse item name `{span}`")
                            elif name not in items:
                                failures.append(f"{rel}:{row + 1}: `{span}` -> no pub fn/struct/enum/trait/const/type `{name}` in {CRATE_DIRS[crate]}/src/")
                        row += 1
                    i = row
                    continue
            # Skip the rest of this table.
            i += 2
            while i < len(lines) and "|" in lines[i] and lines[i].strip():
                i += 1
            continue
        i += 1


def check_paths(rel, lines, failures, counts):
    for lineno, line in enumerate(lines, 1):
        for span in re.findall(r"`([^`\n]+)`", line):
            if not span.startswith(("crates/", "engine/", "games/", "tools/", "docs/", "assets/")):
                continue
            counts["paths"] += 1
            target = os.path.join(ROOT, span)
            if not os.path.exists(target):
                failures.append(f"{rel}:{lineno}: path `{span}` does not exist")


def check_sources(rel, lines, failures, counts):
    i = 0
    in_fence = False
    block = []
    block_start = 0
    while i < len(lines):
        line = lines[i]
        stripped = line.strip()
        if not in_fence and stripped.startswith("```"):
            in_fence = True
            block = []
            block_start = i + 1
            i += 1
            continue
        if in_fence and stripped.startswith("```"):
            in_fence = False
            close_line = i
            nxt = lines[i + 1].strip() if i + 1 < len(lines) else ""
            if nxt.startswith("Source:"):
                counts["blocks"] += 1
                src = nxt[len("Source:"):].strip().strip("`").strip()
                src_path = os.path.join(ROOT, src)
                if not os.path.exists(src_path):
                    failures.append(f"{rel}:{close_line + 2}: Source `{src}` does not exist")
                else:
                    try:
                        with open(src_path, "r", encoding="utf-8", errors="replace") as f:
                            target_lines = [l.rstrip() for l in f.read().splitlines()]
                    except OSError as e:
                        failures.append(f"{rel}:{close_line + 2}: cannot read Source `{src}`: {e}")
                        target_lines = None
                    if target_lines is not None:
                        want = [l.rstrip() for l in block]
                        # Ignore blank lines at the very edges of either side.
                        while want and not want[0]:
                            want.pop(0)
                        while want and not want[-1]:
                            want.pop()
                        if want:
                            found = False
                            n = len(want)
                            for start in range(0, len(target_lines) - n + 1):
                                if target_lines[start:start + n] == want:
                                    found = True
                                    break
                            if not found:
                                failures.append(
                                    f"{rel}:{block_start}-{close_line}: code block is not contained line for line in `{src}`"
                                )
            i += 2 if nxt.startswith("Source:") else 1
            continue
        if in_fence:
            block.append(line)
        i += 1


def main():
    failures = []
    cache = {}
    counts = {"items": 0, "paths": 0, "blocks": 0, "files": 0}
    for rel in DOC_FILES:
        path = os.path.join(ROOT, rel)
        if not os.path.exists(path):
            failures.append(f"{rel}: file does not exist")
            continue
        counts["files"] += 1
        with open(path, "r", encoding="utf-8", errors="replace") as f:
            lines = f.read().splitlines()
        check_tables(rel, lines, failures, cache, counts)
        check_paths(rel, lines, failures, counts)
        check_sources(rel, lines, failures, counts)
    for f in failures:
        print(f)
    if failures:
        print(f"check_docs: {len(failures)} failure(s)")
        return 1
    print(
        f"check_docs: ok ({counts['files']} files, {counts['items']} table items, "
        f"{counts['paths']} paths, {counts['blocks']} sourced code blocks)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
