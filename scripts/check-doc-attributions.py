#!/usr/bin/env python3
"""Fail when a page that declares one run names a different commit as current.

A figure without its population and its input set is not a fact, and a commit
without the run the page names is not an attribution. `docs/BETA-READINESS.md`
claims that every number on it comes from one run, and it did so for two commits
while three older commits survived in its body - which is the failure this checks.

The rule is one line per page:

    <!-- run: 025869c 38fd6a82b9444b3f -->

A page that carries that marker claims a single run - a commit, and optionally the
input set - and then **every other backticked hash in its running text must be on
a line that ends with `<!-- historical -->`**. A page without the marker claims no single run and is not
checked: `docs/COVERAGE.md` is a log of many runs and says so.

There is no allowlist and no configuration. A historical reference is marked where
it is made, by the person making it, in the sentence that makes it - which is also
where a reader needs the marker.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

# The marker names the run: a commit, and optionally the input set that run used.
# Both are allowed everywhere on the page, because both are the page's own claim.
MARKER = re.compile(r"<!--\s*run:\s*([0-9a-f]{7,40})(?:\s+([0-9a-f]{7,40}))?\s*-->")
HISTORICAL = "<!-- historical -->"
# A backticked run of hex characters. Anything with a slash or a colon inside the
# backticks is a path or a URL, not a hash, and is skipped before this matches.
TOKEN = re.compile(r"`([0-9a-f]{7,40})`")


def pages(root: Path) -> list[Path]:
    return sorted(list(root.glob("docs/**/*.md")) + [root / "README.md"])


def main() -> int:
    root = Path(__file__).resolve().parent.parent
    problems: list[str] = []
    checked = 0
    for page in pages(root):
        if not page.exists():
            continue
        text = page.read_text(encoding="utf-8")
        marker = MARKER.search(text)
        if marker is None:
            continue
        checked += 1
        current = [marker.group(1)] + ([marker.group(2)] if marker.group(2) else [])
        in_fence = False
        for number, line in enumerate(text.splitlines(), start=1):
            stripped = line.lstrip()
            if stripped.startswith("```"):
                in_fence = not in_fence
                continue
            if in_fence:
                continue
            for token in TOKEN.findall(line):
                if any(token.startswith(run) or run.startswith(token) for run in current):
                    continue
                if line.rstrip().endswith(HISTORICAL):
                    continue
                problems.append(
                    f"{page.relative_to(root)}:{number}: `{token}` is named as current, "
                    f"and the page declares its run as `{current[0]}`. If it is a historical "
                    f"reference, end the line with {HISTORICAL}."
                )
    if problems:
        print("\n".join(problems), file=sys.stderr)
        return 1
    print(f"doc attributions: {checked} page(s) declare a run, none names another as current")
    return 0


if __name__ == "__main__":
    sys.exit(main())
