#!/usr/bin/env python3
"""Check docs/test-coverage.md against SPEC.md and the tests.

    scripts/spec-coverage.py    # exit 1 when the table is out of date

Every requirement of SPEC.md has exactly one row, and every test a row names
in `backticks` exists. It does not judge whether a test is good enough.
"""

import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TEST = re.compile(r"#\[(?:tokio::test|test|gpui_kit::test)\b[^\n]*\n(?:\s*#\[[^\n]*\n)*\s*(?:async )?fn (\w+)")


def main() -> int:
    spec = (ROOT / "SPEC.md").read_text(encoding="utf-8")
    # BUG-xx entries are fixed defects, not requirements.
    wanted = {i for i in re.findall(r"^- \*\*([A-Z]+-\d+)", spec, re.M) if not i.startswith("BUG-")}
    tests = set()
    for path in (ROOT / "crates").rglob("*.rs"):
        tests.update(TEST.findall(path.read_text(encoding="utf-8")))

    rows, named = Counter(), set()
    for line in (ROOT / "docs/test-coverage.md").read_text(encoding="utf-8").splitlines():
        row = re.match(r"\| ([A-Z]+-\d+) \|", line)
        if row:
            rows[row.group(1)] += 1
            named.update((row.group(1), t) for t in re.findall(r"`(\w+)`", line.split("|")[2]))

    problems = [f"{i} is in SPEC.md but has no row" for i in sorted(wanted - rows.keys())]
    problems += [f"{i} has a row but is not in SPEC.md" for i in sorted(rows.keys() - wanted)]
    problems += [f"{i} has {n} rows" for i, n in sorted(rows.items()) if n > 1]
    problems += [f"{i}: there is no test `{t}`" for i, t in sorted(named) if t not in tests]
    for problem in problems:
        print(f"spec-coverage: {problem}", file=sys.stderr)
    if not problems:
        print(f"spec-coverage: {len(wanted)} requirements, {len({t for _, t in named})} tests named")
    return bool(problems)


if __name__ == "__main__":
    sys.exit(main())
