#!/usr/bin/env python3
"""Fail when a registered figure is typed into the paper instead of cited from the register.

The register only works if the paper reads its numbers from it. A number typed into
`paper.tex` is a number that can drift from the row that owns it, and no amount of
signing in `docs/CLAIMS.md` catches it. This checks the one thing that can be checked
exactly: for every figure in the register, the literal rendering of its distinctive
tokens must not appear in the paper.

What counts as distinctive: a comma-grouped number (`1,292`), a percentage (`13.9%`), or a
decimal with a suffix (`24.47x`). A bare four-digit year in 1900-2099 is not, because
citations carry years and a year is not a measurement. Everything else - section numbers,
DOIs, dates - is left alone, so the check is precise rather than a guess about intent.

Usage: scripts/check-typed-figures.py [--register docs/CLAIMS.md] [--paper docs/research/paper.tex]
Exit status is 1 when any registered figure appears in the paper as typed text.
"""

from __future__ import annotations

import argparse
import re
import sys

ROW = re.compile(r"^\|\s*(C-\d+)\s*\|")
TOKEN = re.compile(r"\d{1,3}(?:,\d{3})+(?:\.\d+)?%?|\d+(?:\.\d+)?%|\d+\.\d+[a-zA-Z]")


def cells(line: str) -> list[str]:
    return [c.strip() for c in line.strip().strip("|").split("|")]


def rows(path: str) -> list[dict[str, str]]:
    found: list[dict[str, str]] = []
    header: dict[str, int] | None = None
    for line in open(path, encoding="utf-8").read().splitlines():
        if not line.startswith("|"):
            header = None
            continue
        if "reviewed_by" in line and header is None:
            header = {name: index for index, name in enumerate(cells(line))}
            continue
        if header is None or not ROW.match(line):
            continue
        values = cells(line)
        found.append({name: (values[i] if i < len(values) else "") for name, i in header.items()})
    return found


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--register", default="docs/CLAIMS.md")
    parser.add_argument("--paper", default="docs/research/paper.tex")
    args = parser.parse_args()

    try:
        paper = open(args.paper, encoding="utf-8").read().splitlines()
    except OSError as error:
        print(f"cannot read {args.paper}: {error}", file=sys.stderr)
        return 1

    failures = 0
    checked = 0
    for row in rows(args.register):
        figure = row.get("figure") or f"{row.get('sole', '')} {row.get('affected', '')}".strip()
        tokens = sorted({token for token in TOKEN.findall(figure)})
        if not tokens:
            continue
        checked += 1
        for number, line in enumerate(paper, start=1):
            for token in tokens:
                if token in line:
                    failures += 1
                    print(
                        f"FAIL {row.get('id', '?')}: the figure token {token!r} is typed into "
                        f"{args.paper} at line {number}; cite the macro instead: {line.strip()[:100]}"
                    )
    if failures:
        print(
            f"{failures} typed figures in {args.paper}: a number in the paper has to come from "
            f"the register, not from the person writing the section",
            file=sys.stderr,
        )
        return 1
    print(f"{checked} registered figures: none typed into {args.paper}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
