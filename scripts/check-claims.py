#!/usr/bin/env python3
"""Check every row of docs/CLAIMS.md against the document it cites.

For a row that cites a file in this repository and a commit, the script reads that file at
that commit with `git show <commit>:<path>` and checks three things:

1. the `section` heading exists in that file at that commit, and the figure is looked for
   inside that section rather than anywhere in the document;
2. every token of the figure appears in that file;
3. if the row has an `expect` literal, the figure's tokens appear in order on that literal's
   line or the line after it, which allows a figure that wraps across a line break. A line
   that is a table row is never joined to the line after it, so a figure cannot be satisfied
   by the next table row. That is what catches a row whose figures were swapped with a
   sibling row's, and a multi-token figure written in reverse;
4. if the `expect` literal names a column after `>>`, the tokens have to appear inside that
   column's cell of the row carrying the literal, not anywhere on the row. That is what
   catches a figure taken from the wrong column of the right row, which is the shape of a
   mis-set C-18: `24.47x` and `34.12x` sit in one row of `docs/BENCHMARKS.md` under
   different release headers, so the row alone cannot tell the two apart. The column name is
   matched against a whole header cell, ignoring case and surrounding backticks, not as a
   substring: `>>v0` does not select `v0.5.0-alpha`. A missing column, a row that is in no
   table, a missing label, and an `expect` cell that ends in `>>` with nothing after it are
   each reported as themselves, not as a missing figure.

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


def is_separator(line: str) -> bool:
    """True for a markdown table's `| --- | --- |` line."""
    if not line.lstrip().startswith("|"):
        return False
    values = cells(line)
    return bool(values) and all(re.fullmatch(r":?-{3,}:?", value) for value in values)


def table_header(lines: list[str], index: int) -> int | None:
    """Return the line number of the header of the table that contains `index`."""
    for candidate in range(index - 1, -1, -1):
        line = lines[candidate]
        if is_separator(line) and candidate > 0 and lines[candidate - 1].lstrip().startswith("|"):
            return candidate - 1
        if not line.lstrip().startswith("|") and line.strip():
            return None
    return None


def normalise(cell: str) -> str:
    """A table header or a named column, compared without markup or case."""
    return cell.strip().strip("`").strip().lower()


def column_cell(lines: list[str], index: int, column: str) -> tuple[str, str]:
    """Return the cell of line `index` under the column named `column`, and why if not.

    The reason is "" when the cell was found, "no-table" when the line is not in a
    table at all, and "no-column" when the table has no header containing `column`.
    They are kept apart because the two failures are different mistakes: a missing
    column is a mistake in the row, and no table is a mistake in the document.
    """
    header = table_header(lines, index)
    if header is None:
        return "", "no-table"
    for position, name in enumerate(cells(lines[header])):
        if normalise(name) == normalise(column):
            values = cells(lines[index])
            return (values[position] if position < len(values) else ""), ""
    return "", "no-column"


def git_show(repo: str, commit: str, path: str) -> str | None:
    result = subprocess.run(
        ["git", "-C", repo, "show", f"{commit}:{path}"],
        capture_output=True,
        text=True,
    )
    return result.stdout if result.returncode == 0 else None


def is_shallow(repo: str) -> bool:
    result = subprocess.run(
        ["git", "-C", repo, "rev-parse", "--is-shallow-repository"],
        capture_output=True,
        text=True,
    )
    return result.stdout.strip() == "true"


def commit_resolves(repo: str, commit: str) -> bool:
    """Whether the commit is in this clone at all.

    A `git show <commit>:<path>` that fails says one of two very different things:
    the path is not in that commit, or the commit is not here to ask. The first is
    a claim about the document; the second is a claim about this clone, and
    reporting it as the first sends the reader to a file that may well be there.
    A shallow clone is the usual cause - CI checks out shallow, and a row that
    cites a commit older than the clone's base then reads as a missing document.
    """
    result = subprocess.run(
        ["git", "-C", repo, "cat-file", "-e", f"{commit}^{{commit}}"],
        capture_output=True,
        text=True,
    )
    return result.returncode == 0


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
            if not commit_resolves(args.repo, commit):
                # Not the document's fault: this clone cannot see the commit, so the
                # row is unverified rather than wrong. Say which, and say why, because
                # "does not exist at <sha>" is a true-looking sentence about a file
                # nobody looked at.
                if is_shallow(args.repo):
                    why = ("this clone is shallow (git rev-parse --is-shallow-repository says "
                           "true), so a commit older than its base is not here; fetch the "
                           "history with git fetch --unshallow")
                else:
                    why = "the commit is not in this clone; fetch it, or cite one that is"
                print(f"FAIL {row_id}: {commit} cannot be resolved in this clone, so {path} at "
                      f"that commit cannot be checked: {why}")
            else:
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

            label, separator, column = expect.partition(">>")
            label = label.strip()
            column = column.strip()
            if separator and not column:
                failures += 1
                print(
                    f"FAIL {row_id}: the expect cell ends in '>>' with no column after it, so "
                    f"nothing would be checked, in {path} at {commit}"
                )
                continue
            if separator and not label:
                failures += 1
                print(
                    f"FAIL {row_id}: the expect cell names a column {column!r} with no row "
                    f"label before '>>', in {path} at {commit}"
                )
                continue

            hit = False
            reason = ""
            seen = False
            for index, line in enumerate(lines):
                if label not in line:
                    continue
                seen = True
                if column:
                    cell, why = column_cell(lines, index, column)
                    if not why and ordered(cell):
                        hit = True
                        break
                    if why and not reason:
                        reason = why
                    continue
                window = line
                if not line.lstrip().startswith("|"):
                    following = lines[index + 1] if index + 1 < len(lines) else ""
                    if not following.lstrip().startswith("|"):
                        window = line + "\n" + following
                if ordered(window):
                    hit = True
                    break
            if not hit:
                failures += 1
                if not seen:
                    print(
                        f"FAIL {row_id}: no line in {path} at {commit} carries the label "
                        f"{label!r}"
                    )
                elif column and reason == "no-column":
                    print(
                        f"FAIL {row_id}: no column named {column!r} in the table at the line "
                        f"carrying {label!r} in {path} at {commit}"
                    )
                elif column and reason == "no-table":
                    print(
                        f"FAIL {row_id}: the line carrying {label!r} is not in a table, so it "
                        f"has no column {column!r}, in {path} at {commit}"
                    )
                elif column:
                    print(
                        f"FAIL {row_id}: {label!r} in the column {column!r} does not carry "
                        f"the figure {figure!r}, in order, in {path} at {commit}"
                    )
                else:
                    print(
                        f"FAIL {row_id}: {label!r} and the figure {figure!r}, in order and "
                        f"within one table row, are not both present in {path} at {commit}"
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
