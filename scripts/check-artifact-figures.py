#!/usr/bin/env python3
"""Fail when a page states a size or digest that the committed object does not have.

`control.so` was added at 09:51 on 1 January with the page line that describes it -
2,928 bytes, SHA-256 c4cd4fc6. At 13:44 the same day it was rebuilt without vectorised
bodies, which made it 2,584 bytes and 577e2f81. The rebuild commit had no reason to
read the page and nothing told it to, so the page was right for four hours and wrong
from then on.

Nothing did anything wrong in that story, which is the point: a commit that changes an
artifact and a page that describes the artifact are two files with no link between
them. The link has to be a check or it does not exist, and this is that check.

For every object committed beside a `.sha256` sidecar, the sidecar is compared with the
object, and then every page under docs/ that names the object has the figures it states
compared with the object's real size and digest. A number in prose that nothing derives
is a number that can only go stale.

A line that states a figure from history rather than from the object says so in the
line - the word `historical` - and is reported as a NOTE rather than compared. The
escape is a word in the page, so it is visible to whoever reads the page, which is the
point: an exception nobody can see is how the first figure went stale.

Usage: scripts/check-artifact-figures.py [--root .]
Exit status is 1 when a sidecar disagrees with its object, or a stated figure does not
match the object it describes.
"""

from __future__ import annotations

import argparse
import hashlib
import re
import sys
from pathlib import Path

SIZE = re.compile(r"([\d,]+)\s+bytes")
DIGEST = re.compile(r"\b[0-9a-f]{64}\b")


def sidecars(root: Path) -> list[Path]:
    """Every `<object>.sha256` committed beside the object it describes."""
    return sorted(path for path in root.rglob("*.sha256")
                  if ".git" not in path.parts and path.with_suffix("").exists())


def stated(line: str) -> tuple[list[int], list[str]]:
    sizes = [int(found.replace(",", "")) for found in SIZE.findall(line)]
    digests = DIGEST.findall(line)
    return sizes, digests


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", default=".")
    args = parser.parse_args()
    root = Path(args.root)

    failures = 0
    checked = 0
    for sidecar in sidecars(root):
        obj = sidecar.with_suffix("")
        digest = hashlib.sha256(obj.read_bytes()).hexdigest()
        size = obj.stat().st_size
        recorded = sidecar.read_text().split()
        if not recorded or recorded[0] != digest:
            failures += 1
            print(f"FAIL {sidecar}: the sidecar says {recorded[0] if recorded else 'nothing'}, "
                  f"the object is {digest}")
            continue
        print(f"PASS {sidecar}: the sidecar matches {obj.name}, {size:,} bytes {digest[:8]}...")
        for page in sorted((root / "docs").rglob("*.md")):
            for number, line in enumerate(page.read_text(encoding="utf-8").splitlines(), 1):
                if obj.name not in line:
                    continue
                checked += 1
                if "historical" in line.lower():
                    print(f"NOTE {page}:{number}: marked historical, so its figures are not "
                          f"compared with the object")
                    continue
                sizes, digests = stated(line)
                failures_on_line = 0
                for claimed in sizes:
                    if claimed != size:
                        failures += 1
                        failures_on_line += 1
                        print(f"FAIL {page}:{number}: says {claimed:,} bytes for {obj.name}, "
                              f"which is {size:,} bytes")
                for claimed in digests:
                    if claimed != digest:
                        failures += 1
                        failures_on_line += 1
                        print(f"FAIL {page}:{number}: says {claimed} for {obj.name}, "
                              f"which is {digest}")
                if (sizes or digests) and not failures_on_line:
                    print(f"PASS {page}:{number}: every figure stated for {obj.name} matches")
    if not checked:
        print("no page states a figure for a committed artifact; the check had nothing to read")
    if failures:
        print(f"{failures} figure(s) disagree with the object they describe", file=sys.stderr)
        return 1
    print(f"artifact figures: {checked} line(s) read, every figure matches the object")
    return 0


if __name__ == "__main__":
    sys.exit(main())
