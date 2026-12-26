#!/usr/bin/env python3
"""Fail when a registered figure is typed into the paper instead of cited from the register.

The register only works if the paper reads its numbers from it. A number typed into
`paper.tex` is a number that can drift from the row that owns it, and no amount of
signing in `docs/CLAIMS.md` catches it. This checks the one thing that can be checked
exactly: for every figure in the register, the literal rendering of its distinctive
tokens must not appear in the paper.

What counts as distinctive: any integer of three or more digits, a comma-grouped number
(`1,292`), a percentage (`13.9%`), or a decimal with a suffix (`24.47x`). Two rules exist
because their absence let real figures through: a three-digit cause count such as `345` is
a measurement, and a comma-grouped figure typed without its comma (`1292`) is the same
figure. The only exclusion is a bare four-digit year in 1900-2099, because citations carry
years and a year is not a measurement; a figure that is itself comma-grouped keeps both
forms, so `1,999` is caught whether it is typed as `1,999` or as `1999`. Section numbers,
DOIs and dates are otherwise left alone, so the check is precise rather than a guess about
intent.

Usage: scripts/check-typed-figures.py [--register docs/CLAIMS.md] [--paper docs/research/paper.tex]
Exit status is 1 when any registered figure appears in the paper as typed text.
"""

from __future__ import annotations

import argparse
import re
import sys

ROW = re.compile(r"^\|\s*(C-\d+)\s*\|")
NUMBER = re.compile(r"\d[\d,]*(?:\.\d+)?%?|\d+\.\d+[a-zA-Z]")


def distinctive(token: str) -> bool:
    """Is this number a measurement rather than a year or a page number?"""
    if re.fullmatch(r"\d{4}", token) and 1900 <= int(token) <= 2099:
        return False
    if "," in token or "%" in token or re.search(r"\.\d", token):
        return True
    return len(re.sub(r"\D", "", token)) >= 3


def tokens_in(figure: str) -> set[str]:
    """Every form of a figure that would count as typing it into the paper.

    A grouped number is also checked without its commas: `1,292` typed as `1292` is the
    same figure, and a check that only knows the grouped form misses it.
    """
    found: set[str] = set()
    for token in NUMBER.findall(figure):
        if not distinctive(token):
            continue
        found.add(token)
        if "," in token:
            found.add(token.replace(",", ""))
    return found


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
        tokens = sorted(tokens_in(figure))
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
