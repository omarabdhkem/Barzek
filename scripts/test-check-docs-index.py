#!/usr/bin/env python3
"""Prove check-docs-index.py refuses bad input, in both directions and in every link form.

The check reads three link forms - inline, a reference definition, and a raw anchor - and
it used to read only the first. That failed both ways: a page listed by reference style
was reported as unlinked (a false red), and a reference definition pointing at a page that
is gone was never resolved at all (a false green). A check that has never been shown to
refuse anything is a check nobody knows works, so each case below is a temporary docs tree
with one deliberate defect and an expected exit status.

Usage: scripts/test-check-docs-index.py
Exit status is 1 when the check disagrees with the expectation.
"""

from __future__ import annotations

import subprocess
import sys
import tempfile
from pathlib import Path

CHECK = Path(__file__).resolve().parent / "check-docs-index.py"


def run_case(name: str, index_text: str, pages: dict[str, str], want: int, want_text: str = "") -> bool:
    with tempfile.TemporaryDirectory() as work:
        docs = Path(work) / "docs"
        docs.mkdir()
        for page, body in pages.items():
            (docs / page).write_text(body, encoding="utf-8")
        index = docs / "README.md"
        index.write_text(index_text, encoding="utf-8")
        done = subprocess.run(
            [sys.executable, str(CHECK), "--index", str(index)],
            capture_output=True, text=True,
        )
        got = done.returncode
        output = done.stdout + done.stderr
        ok = got == want and want_text in output
        print(f"{'PASS' if ok else 'FAIL'}  {name}: exit {got}, wanted {want}"
              + ("" if ok else f"\n      output: {output.strip()}"))
        return ok


def main() -> int:
    results = [
        run_case("inline link to a real page",
                 "See [the page](PAGE.md).\n", {"PAGE.md": "x\n"}, 0),
        run_case("reference definition to a real page",
                 "See [the page][p].\n\n[p]: PAGE.md\n", {"PAGE.md": "x\n"}, 0),
        run_case("raw anchor to a real page",
                 '<a href="PAGE.md">the page</a>\n', {"PAGE.md": "x\n"}, 0),
        run_case("all three forms, three pages",
                 "A [a](A.md), B [b][b], C <a href=\"C.md\">c</a>.\n\n[b]: B.md\n",
                 {"A.md": "x\n", "B.md": "x\n", "C.md": "x\n"}, 0),
        run_case("reference definition to a missing page",
                 "See [the page][p].\n\n[p]: GONE.md\n", {"PAGE.md": "x\n"}, 1,
                 "which does not exist"),
        run_case("inline link to a missing page",
                 "See [the page](GONE.md).\n", {"PAGE.md": "x\n"}, 1,
                 "which does not exist"),
        run_case("raw anchor to a missing page",
                 '<a href="GONE.md">gone</a>\n', {"PAGE.md": "x\n"}, 1,
                 "which does not exist"),
        run_case("a page nobody links",
                 "See [the page](PAGE.md).\n", {"PAGE.md": "x\n", "ORPHAN.md": "x\n"}, 1,
                 "is not linked from"),
    ]
    failed = [i for i, ok in enumerate(results) if not ok]
    if failed:
        print(f"test-check-docs-index: {len(failed)} of {len(results)} cases disagreed")
        return 1
    print(f"test-check-docs-index: all {len(results)} cases behaved as expected")
    return 0


if __name__ == "__main__":
    sys.exit(main())
