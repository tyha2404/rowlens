#!/usr/bin/env python3
"""Write THIRD_PARTY_LICENSES.txt: the licenses of everything in the binary.

The packages ship this file, because MIT, BSD, Apache-2.0 and MPL-2.0 all ask
for their notice to travel with binaries. Run it after changing dependencies:

    scripts/third-party-licenses.py            # rewrite the file
    scripts/third-party-licenses.py --check    # fail if it is out of date (CI)

It also fails when a crate can only be used under a license that is not in
ALLOWED, so a copyleft dependency cannot slip in unnoticed.
"""
import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD_PARTY_LICENSES.txt"
APP = "rowlens-app"
# In order of preference: for "A OR B" the first allowed one is used.
ALLOWED = [
    "MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause",
    "BSD-3-Clause", "ISC", "Zlib", "0BSD", "BSL-1.0", "Unicode-3.0", "MIT-0",
    "CC0-1.0", "Unlicense", "NCSA", "CDLA-Permissive-2.0", "MPL-2.0",
]
LICENSE_FILE = re.compile(r"^(licen[sc]e|copying|copyright|notice|unlicense)", re.I)
BUNDLED = [
    ("JetBrains Mono (font)", "OFL-1.1", "crates/rowlens-app/assets/fonts/OFL.txt"),
    ("DejaVu Sans (font)", "Bitstream Vera / DejaVu", "crates/rowlens-report/fonts/LICENSE-DejaVu.txt"),
]


def choose(expression):
    """The licenses used from an SPDX expression, or None if not allowed."""
    tokens = re.findall(r"\(|\)|[^\s()]+", expression.replace("/", " OR "))
    pos = 0

    def peek():
        return tokens[pos] if pos < len(tokens) else None

    def atom():
        nonlocal pos
        token = tokens[pos]
        pos += 1
        if token == "(":
            inner = either()
            pos += 1  # ")"
            return inner
        if peek() == "WITH":
            token = f"{token} WITH {tokens[pos + 1]}"
            pos += 2
        return [token] if token in ALLOWED else None

    def both():
        nonlocal pos
        parts = [atom()]
        while peek() == "AND":
            pos += 1
            parts.append(atom())
        if any(p is None for p in parts):
            return None
        return list(dict.fromkeys(x for p in parts for x in p))

    def either():
        nonlocal pos
        options = [both()]
        while peek() == "OR":
            pos += 1
            options.append(both())
        options = [o for o in options if o is not None]
        return min(options, key=lambda o: (len(o), ALLOWED.index(o[0])), default=None)

    return either()


def linked_packages():
    """Crates.io packages the app links on any platform (no dev/build deps)."""
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT))
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    todo = [i for i, p in packages.items() if p["name"] == APP]
    seen = set()
    while todo:
        current = todo.pop()
        if current in seen:
            continue
        seen.add(current)
        for dep in nodes[current]["deps"]:
            if any(kind["kind"] is None for kind in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    members = set(meta["workspace_members"])
    return sorted((packages[i] for i in seen - members),
                  key=lambda p: (p["name"], p["version"]))


def license_texts(package, used):
    folder = Path(package["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and LICENSE_FILE.match(f.name))
    if package["license_file"] and (folder / package["license_file"]).is_file():
        files.append(folder / package["license_file"])
    # Dual-licensed crates: only the text of the license that is used, plus
    # files that are not named after one (LICENSE, COPYRIGHT, NOTICE).
    if used == ["MIT"]:
        files = [f for f in files
                 if not re.search(r"apache|zlib|unlicense|bsd|boost|cc0|gpl", f.name, re.I)] or files
    texts = []
    for file in dict.fromkeys(files):
        text = file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n")
        text = "\n".join(line.rstrip() for line in text.split("\n")).strip("\n")
        if text:
            texts.append(text)
    return texts


def render():
    rows, by_text, refused = [], defaultdict(list), []
    for package in linked_packages():
        label = f'{package["name"]} {package["version"]}'
        used = choose(package["license"] or "")
        if used is None:
            refused.append(f'{label}: {package["license"]}')
            continue
        source = package["repository"] or f'https://crates.io/crates/{package["name"]}'
        row = f'{label} ({" AND ".join(used)}) {source}'
        texts = license_texts(package, used)
        if not texts:  # the crate ships no license file: name its authors
            authors = ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in package["authors"])
            row += f' - Copyright {authors or "the " + package["name"] + " authors"}'
        rows.append(row)
        for text in texts:
            by_text[text].append(label)
    if refused:
        sys.exit("License not allowed (see ALLOWED):\n  " + "\n  ".join(refused))

    rule = "=" * 78
    parts = [
        "Rowlens is licensed under the Apache License 2.0 (see LICENSE).",
        "It includes the third-party software below, each under its own license.",
        "The source of every crate, unmodified unless noted, is at its repository",
        "and on https://crates.io. gpui-component is patched; the changed source is in",
        "vendor/gpui-component of the Rowlens repository.",
        "",
        "Generated by scripts/third-party-licenses.py. Do not edit.",
        "",
        *rows,
    ]
    for name, spdx, path in BUNDLED:
        parts += ["", rule, f"{name} ({spdx})", rule, "",
                  (ROOT / path).read_text(encoding="utf-8").replace("\r\n", "\n").strip("\n")]
    for text, users in sorted(by_text.items(), key=lambda item: item[1]):
        parts += ["", rule, "Used by: " + ", ".join(dict.fromkeys(users)), rule, "", text]
    return "\n".join(parts) + "\n"


def main():
    content = render()
    if "--check" in sys.argv[1:]:
        if not OUT.exists() or OUT.read_text(encoding="utf-8") != content:
            sys.exit(f"{OUT.name} is out of date: run scripts/third-party-licenses.py")
        print(f"{OUT.name} is up to date")
    else:
        OUT.write_text(content, encoding="utf-8", newline="\n")
        print(f"wrote {OUT.name} ({len(content) // 1024} KiB)")


if __name__ == "__main__":
    main()
