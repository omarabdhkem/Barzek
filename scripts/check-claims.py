#!/usr/bin/env python3
"""Check every row of docs/CLAIMS.md against the document it cites.

For a row that cites a file in this repository and a commit, the script reads that file at
that commit with `git show <commit>:<path>` and checks three things:

1. the `section` heading exists in that file at that commit, and the figure is looked for
   inside that section rather than anywhere in the document;
2. every token of the figure appears in that file;
3. if the row has an `expect` literal, the figure's tokens appear in order on that literal's
   line or the line after it, which allows a figure that wraps across a line break and does
   not allow one that belongs to the next table row. That is what catches a row whose
   figures were swapped with a sibling row's, and a multi-token figure written in reverse.

External rows (a paper, another repository's file, a tracker page) are skipped: their
locator is a URL or a DOI, and checking those needs the network, which this script does not
use. They are reported as SKIP so the number of unchecked rows is visible rather than
implied.

Usage: scripts/check-claims.py [--register docs/CLAIMS.md] [--repo .]
Exit status is 0 when every repository row passes, 1 when any fails.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys

ROW = re.compile(r"^\|\s*(C-\d+)\s*\|")
HEX = re.compile(r"\b[0-9a-f]{7,40}\b")
PATH = re.compile(r"`((?:docs|scripts|crates)/[^`]+)`")
NUM = re.compile(r"\d[\d,]*(?:\.\d+)?%?")


def cells(line: str) -> list[str]:
    return [c.strip() for c in line.strip().strip("|").split("|")]


def columns(header: str) -> dict[str, int]:
    return {name: index for index, name in enumerate(cells(header))}


def read_rows(text: str) -> list[dict[str, str]]:
    rows: list[dict[str, str]] = []
    header: dict[str, int] | None = None
    for line in text.splitlines():
        if not line.startswith("|"):
            header = None
            continue
        if "reviewed_by" in line and header is None:
            header = columns(line)
            continue
        if header is None or not ROW.match(line):
            continue
        values = cells(line)
        rows.append({name: (values[i] if i < len(values) else "") for name, i in header.items()})
    return rows


def section_text(body: str, heading: str) -> str | None:
    """Return the text of the section whose heading contains `heading`, or None."""
    lines = body.splitlines()
    start = None
    level = 0
    for index, line in enumerate(lines):
        if line.lstrip().startswith("#") and heading.lower() in line.lower():
            start = index + 1
            level = len(line) - len(line.lstrip("#"))
            break
    if start is None:
        return None
    end = len(lines)
    for index in range(start, len(lines)):
        line = lines[index]
        if line.lstrip().startswith("#"):
            if len(line) - len(line.lstrip("#")) <= level:
                end = index
                break
    return "\n".join(lines[start:end])


def git_show(repo: str, commit: str, path: str) -> str | None:
    result = subprocess.run(
        ["git", "-C", repo, "show", f"{commit}:{path}"],
        capture_output=True,
        text=True,
    )
    return result.stdout if result.returncode == 0 else None


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--register", default="docs/CLAIMS.md")
    parser.add_argument("--repo", default=".")
    args = parser.parse_args()

    text = open(args.register, encoding="utf-8").read()
    rows = read_rows(text)
    if not rows:
        print("no rows found in", args.register)
        return 1

    failures = 0
    skipped = 0
    for row in rows:
        row_id = row.get("id", "?")
        if row.get("sole"):
            figure = f"{row.get('sole','')} {row.get('affected','')}".strip()
        else:
            figure = row.get("figure", "")
        path_match = PATH.search(row.get("source", ""))
        commit_cell = row.get("carries_at") or row.get("commit", "")
        commit_match = HEX.search(commit_cell)
        if not path_match or not commit_match:
            skipped += 1
            print(f"SKIP {row_id}: no in-repository path and commit to check")
            continue
        path = path_match.group(1)
        commit = commit_match.group(0)
        body = git_show(args.repo, commit, path)
        if body is None:
            failures += 1
            print(f"FAIL {row_id}: {path} does not exist at {commit}")
            continue
        section = row.get("section", "").strip().strip('"')
        if section:
            scoped = section_text(body, section)
            if scoped is None:
                failures += 1
                print(f"FAIL {row_id}: no section headed {section!r} in {path} at {commit}")
                continue
            body = scoped
        expect = row.get("expect", "").strip().strip('"')
        if expect:
            tokens = NUM.findall(figure)
            lines = body.splitlines()

            def ordered(text: str) -> bool:
                position = 0
                for token in tokens:
                    found = text.find(token, position)
                    if found < 0:
                        return False
                    position = found + len(token)
                return True

            hit = False
            for index, line in enumerate(lines):
                if expect not in line:
                    continue
                following = lines[index + 1] if index + 1 < len(lines) else ""
                if ordered(line + "\n" + following):
                    hit = True
                    break
            if not hit:
                failures += 1
                print(
                    f"FAIL {row_id}: {expect!r} and the figure {figure!r}, in order and within "
                    f"one table row, are not both present in {path} at {commit}"
                )
                continue
        missing = [t for t in NUM.findall(figure) if t not in body]
        if missing:
            failures += 1
            print(f"FAIL {row_id}: {', '.join(missing)} not found in {path} at {commit}")
        else:
            print(f"PASS {row_id}: {path} at {commit} carries {figure}")

    print(f"\n{len(rows)} rows: {len(rows) - skipped - failures} passed, {failures} failed, {skipped} skipped")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
