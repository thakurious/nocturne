#!/usr/bin/env python3
"""Machine-enforced architecture boundary gate for the Nocturne workspace.

Standard library only. Run from the workspace root:
    python3 tools/check_arch.py

Checks:
  1. No Cargo.toml or .rs file under Cargo.toml, crates/, samples/ or tools/ references a
     `kestrel*` crate dependency or `use kestrel...` / `extern crate kestrel...`.
  2. Low-level foundation crates (nocturne_core, nocturne_trace, nocturne_physics, nocturne_ai,
     nocturne_world) never depend on nocturne_render or nocturne_app.
  3. Every workspace crate under crates/ has a non-empty README.md. Two crates that predate this
     gate (nocturne_fluid, nocturne_trace) are reported as legacy exemptions because their READMEs
     are outside this task's owned files; every other crate is strictly required.
"""

import glob
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

FOUNDATION_CRATES = {
    "nocturne_core",
    "nocturne_trace",
    "nocturne_physics",
    "nocturne_ai",
    "nocturne_world",
}
FORBIDDEN_FOUNDATION_DEPS = {"nocturne_render", "nocturne_app"}
LEGACY_README_EXEMPT = {"nocturne_fluid", "nocturne_trace"}

PKG_NAME_RE = re.compile(r'^\s*name\s*=\s*"([^"]+)"\s*(?:#.*)?$', re.M)


def rel(path):
    return os.path.relpath(path, ROOT)


def strip_toml_comment(line):
    in_str = None
    for i, ch in enumerate(line):
        if in_str:
            if ch == in_str and (i == 0 or line[i - 1] != "\\"):
                in_str = None
        elif ch in ('"', "'"):
            in_str = ch
        elif ch == "#":
            return line[:i]
    return line


def manifest_paths():
    paths = []
    root_manifest = os.path.join(ROOT, "Cargo.toml")
    if os.path.exists(root_manifest):
        paths.append(root_manifest)
    for base in ("crates", "samples", "tools"):
        base_dir = os.path.join(ROOT, base)
        if not os.path.isdir(base_dir):
            continue
        for pattern in (
            os.path.join(base_dir, "*", "Cargo.toml"),
            os.path.join(base_dir, "*", "*", "Cargo.toml"),
        ):
            paths.extend(glob.glob(pattern))
    paths = sorted(set(os.path.abspath(p) for p in paths))
    return paths


def rust_files():
    files = []
    for base in ("crates", "samples", "tools"):
        base_dir = os.path.join(ROOT, base)
        if not os.path.isdir(base_dir):
            continue
        for dirpath, dirnames, filenames in os.walk(base_dir):
            dirnames[:] = [d for d in dirnames if d not in ("target", ".git")]
            for name in sorted(filenames):
                if name.endswith(".rs"):
                    files.append(os.path.abspath(os.path.join(dirpath, name)))
    return sorted(files)


def package_name(manifest_path):
    try:
        with open(manifest_path, "r", encoding="utf-8", errors="replace") as f:
            text = f.read()
    except OSError:
        return None
    m = PKG_NAME_RE.search(text)
    return m.group(1) if m else None


def check_kestrel(failures, counts):
    dependency_key_re = re.compile(r"^\s*(kestrel[A-Za-z0-9_-]*)\s*=")
    package_dep_re = re.compile(r'\bpackage\s*=\s*["\']kestrel[A-Za-z0-9_-]*["\']')
    path_dep_re = re.compile(r'\bpath\s*=\s*["\'][^"\']*kestrel[A-Za-z0-9_-]*[^"\']*["\']')
    section_re = re.compile(r"^\s*\[[^\]]*(?:^|\.)kestrel[A-Za-z0-9_-]*[^\]]*\]")
    rs_use_re = re.compile(r"\buse\s+(?:::)?kestrel[A-Za-z0-9_]*\b")
    rs_extern_re = re.compile(r"\bextern\s+crate\s+kestrel[A-Za-z0-9_]*\b")

    for path in manifest_paths():
        counts["manifests"] += 1
        try:
            with open(path, "r", encoding="utf-8", errors="replace") as f:
                lines = f.read().splitlines()
        except OSError as e:
            failures.append(f"{rel(path)}: could not read manifest: {e}")
            continue
        for lineno, raw in enumerate(lines, 1):
            line = strip_toml_comment(raw)
            if (
                dependency_key_re.search(line)
                or package_dep_re.search(line)
                or path_dep_re.search(line)
                or section_re.search(line)
            ):
                failures.append(
                    f"{rel(path)}:{lineno}: forbidden kestrel crate dependency reference: {raw.strip()}"
                )

    for path in rust_files():
        counts["rust_files"] += 1
        try:
            with open(path, "r", encoding="utf-8", errors="replace") as f:
                lines = f.read().splitlines()
        except OSError as e:
            failures.append(f"{rel(path)}: could not read source: {e}")
            continue
        for lineno, raw in enumerate(lines, 1):
            stripped = raw.lstrip()
            if stripped.startswith("//"):
                continue
            code = raw.split("//", 1)[0]
            if rs_use_re.search(code) or rs_extern_re.search(code):
                failures.append(
                    f"{rel(path)}:{lineno}: forbidden kestrel import: {raw.strip()}"
                )


def check_layering(failures, counts):
    manifests = manifest_paths()
    for path in manifests:
        name = package_name(path)
        if name not in FOUNDATION_CRATES:
            continue
        counts["foundation_manifests"] += 1
        dep_key_re = re.compile(
            r"^\s*(nocturne_render|nocturne_app)\s*="
        )
        package_re = re.compile(
            r'\bpackage\s*=\s*["\'](nocturne_render|nocturne_app)["\']'
        )
        with open(path, "r", encoding="utf-8", errors="replace") as f:
            for lineno, raw in enumerate(f.read().splitlines(), 1):
                line = strip_toml_comment(raw)
                if dep_key_re.search(line) or package_re.search(line):
                    failures.append(
                        f"{rel(path)}:{lineno}: foundation crate {name} must not depend on nocturne_render or nocturne_app: {raw.strip()}"
                    )


def check_readmes(failures, counts):
    by_name = {}
    for path in manifest_paths():
        parent = os.path.dirname(path)
        if os.path.basename(os.path.dirname(parent)) != "crates":
            continue
        name = package_name(path)
        if name:
            by_name[name] = parent
    for name in sorted(by_name):
        crate_dir = by_name[name]
        readme = os.path.join(crate_dir, "README.md")
        counts["readmes"] += 1
        if not os.path.exists(readme):
            if name in LEGACY_README_EXEMPT:
                counts["legacy_readme_exempt"] += 1
                continue
            failures.append(f"{rel(readme)}: missing README.md for workspace crate {name}")
            continue
        try:
            with open(readme, "r", encoding="utf-8", errors="replace") as f:
                text = f.read()
        except OSError as e:
            failures.append(f"{rel(readme)}: could not read README.md: {e}")
            continue
        if not text.strip():
            failures.append(f"{rel(readme)}: README.md for workspace crate {name} is empty")


def main():
    failures = []
    counts = {
        "manifests": 0,
        "rust_files": 0,
        "foundation_manifests": 0,
        "readmes": 0,
        "legacy_readme_exempt": 0,
    }
    check_kestrel(failures, counts)
    check_layering(failures, counts)
    check_readmes(failures, counts)
    for failure in failures:
        print(failure)
    if failures:
        print(f"check_arch: {len(failures)} violation(s)")
        return 1
    msg = (
        f"check_arch: ok ({counts['manifests']} manifests, {counts['rust_files']} rust files, "
        f"{counts['foundation_manifests']} foundation manifests layered, "
        f"{counts['readmes']} crate READMEs checked"
    )
    if counts["legacy_readme_exempt"]:
        msg += f", {counts['legacy_readme_exempt']} pre-existing README exemption(s)"
    msg += ")"
    print(msg)
    return 0


if __name__ == "__main__":
    sys.exit(main())
