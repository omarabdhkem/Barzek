#!/usr/bin/env python3
"""Turn docs/CLAIMS.md into docs/research/claims.tex.

One macro per row, named after the row id: C-01 becomes \\claimCone, C-12 becomes
\\claimCtwelve. A figure is LaTeX-escaped on the way out, so a percent sign in a share cannot comment out
the macro's closing brace and break the build the first time a claim is signed. A row whose
reviewed_by or accepted_by is empty renders as a loud
placeholder rather than a number, so an unsigned claim cannot reach a PDF that looks
finished. --strict makes any unsigned row a non-zero exit, which is what the build
target uses.

Usage: scripts/gen-claims-tex.py [--register docs/CLAIMS.md] [--out docs/research/claims.tex] [--strict]
"""

from __future__ import annotations

import argparse
import re
import sys

ROW = re.compile(r"^\|\s*C-(\d+)\s*\|")
def _words() -> list[str]:
    """Number names for macro suffixes, so the convention does not change at a boundary.

    The pattern is \\claimC plus the number spelled out; a table that silently switched to
    \\claimC71 at the thirty-eighth row would be a naming convention that changes where nobody
    is looking.
    """
    ones = "zero one two three four five six seven eight nine".split()
    teens = "ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen".split()
    tens = "twenty thirty forty fifty sixty seventy eighty ninety".split()
    words = ones + teens
    for ten in tens:
        words.append(ten)
        words.extend(ten + one for one in ones[1:])
    return words


WORDS = _words()


LATEX_SPECIALS = {
    "\\": r"\textbackslash{}",
    "%": r"\%",
    "_": r"\_",
    "&": r"\&",
    "#": r"\#",
    "$": r"\$",
    "{": r"\{",
    "}": r"\}",
    "~": r"\textasciitilde{}",
    "^": r"\textasciicircum{}",
}


def latex(text: str) -> str:
    """Escape a figure so a percent sign cannot comment out the macro's closing brace."""
    return "".join(LATEX_SPECIALS.get(character, character) for character in text)


def cells(line: str) -> list[str]:
    return [c.strip() for c in line.strip().strip("|").split("|")]


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--register", default="docs/CLAIMS.md")
    parser.add_argument("--out", default="docs/research/claims.tex")
    parser.add_argument("--strict", action="store_true")
    args = parser.parse_args()

    header: dict[str, int] | None = None
    macros: list[str] = []
    unsigned: list[str] = []
    for line in open(args.register, encoding="utf-8").read().splitlines():
        if not line.startswith("|"):
            header = None
            continue
        if "reviewed_by" in line and header is None:
            header = {name: index for index, name in enumerate(cells(line))}
            continue
        match = ROW.match(line)
        if header is None or not match:
            continue
        values = cells(line)
        row = {name: (values[i] if i < len(values) else "") for name, i in header.items()}
        number = int(match.group(1))
        name = "claimC" + (WORDS[number] if number < len(WORDS) else str(number))
        figure = row.get("figure") or f"{row.get('sole','')} / {row.get('affected','')}"
        signed = row.get("reviewed_by", "") and row.get("accepted_by", "")
        if signed:
            macros.append(f"\\newcommand{{\\{name}}}{{{latex(figure)}}}")
        else:
            unsigned.append(row.get("id", f"C-{number}"))
            macros.append(f"\\newcommand{{\\{name}}}{{\\textbf{{[UNSIGNED {row.get('id', '')}]}}}}")

    with open(args.out, "w", encoding="utf-8") as handle:
        handle.write("% Generated from docs/CLAIMS.md by scripts/gen-claims-tex.py. Do not edit.\n")
        handle.write("\n".join(macros) + "\n")

    print(f"{len(macros)} macros written to {args.out}; {len(unsigned)} unsigned: {', '.join(unsigned) or 'none'}")
    if args.strict and unsigned:
        print("strict: refusing to build a paper that cites an unsigned claim", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
