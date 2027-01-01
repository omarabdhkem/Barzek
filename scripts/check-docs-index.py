#!/usr/bin/env python3
"""Fail when a page under docs/ is not linked from the index, or the index links a page that is gone.

`docs/README.md` says every file in the directory is listed on it. That sentence was
false twice - once when two pages were added without an entry, once when two more were -
because nothing could fail when it stopped being true. This is the command that can.

The comparison is between two lists and nothing else: every file under `docs/` (the index
itself excepted) against every link on the index page. A link to a directory covers the
files under it, which is how the paper sources under `research/` are listed. Both
directions are checked, because an index that omits a page and an index that points at a
page nobody can open are the same defect seen from opposite ends.

Three link forms are read, because the repository writes all three: inline `[text](target)`,
a reference definition `[label]: target`, and a raw `<a href="target">`. It read only the
first, which failed both ways - a page listed by reference style was reported as unlinked,
a false red, and a reference definition pointing at a page that is gone was never resolved
at all, a false green. The second is the one that mattered: catching a link that goes
nowhere is this check's whole job, and a whole link style was outside what it read.

Usage: scripts/check-docs-index.py [--index docs/README.md]
Exit status is 1 when a page is unlinked, or when a link resolves to nothing.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

LINK = re.compile(r"\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
# A reference definition at the start of a line: [label]: target "optional title".
REFDEF = re.compile(r"^ {0,3}\[[^\]]+\]:\s*<?([^\s>]+)>?(?:\s+\"[^\"]*\")?\s*$", re.M)
# A raw anchor. The index is markdown, but a hand-written table can carry one.
ANCHOR = re.compile(r"<a\s[^>]*href=[\"']([^\"']+)[\"']", re.I)


def linked_paths(index_text: str, docs_dir: Path) -> list[Path]:
    """Resolve every local link on the index page, ignoring URLs and bare anchors."""
    targets: list[Path] = []
    found = LINK.findall(index_text) + REFDEF.findall(index_text) + ANCHOR.findall(index_text)
    for raw in found:
        if raw.startswith(("http://", "https://", "mailto:", "#")):
            continue
        target = raw.split("#", 1)[0]
        if not target:
            continue
        resolved = (docs_dir / target).resolve()
        targets.append(resolved)
    return targets


def covered(path: Path, targets: list[Path]) -> bool:
    """Is this file one of the targets, or under a target directory?"""
    for target in targets:
        if path == target:
            return True
        if target.is_dir() and target in path.parents:
            return True
    return False


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--index", default=None, help="index page, default docs/README.md")
    args = parser.parse_args()

    root = Path(__file__).resolve().parent.parent
    index = Path(args.index).resolve() if args.index else root / "docs" / "README.md"
    docs_dir = index.parent
    if not index.is_file():
        print(f"docs index: {index} does not exist", file=sys.stderr)
        return 1

    targets = linked_paths(index.read_text(encoding="utf-8"), docs_dir)
    pages = sorted(
        path for path in docs_dir.rglob("*") if path.is_file() and path != index
    )

    unlinked = [page for page in pages if not covered(page, targets)]
    dead = [
        target
        for target in targets
        if not target.exists() and target != index
    ]

    def shown(path: Path) -> str:
        """A path for a message, relative to whatever it is actually under.

        The failure path used to call relative_to(root) unconditionally, so a check run
        with --index outside the repository crashed with a traceback instead of printing
        the page it was unhappy about - and a traceback is a message nobody can act on.
        """
        for base in (root, docs_dir):
            try:
                return str(path.relative_to(base))
            except ValueError:
                continue
        return str(path)

    for page in unlinked:
        print(
            f"docs index: {shown(page)} is not linked from {shown(index)}",
            file=sys.stderr,
        )
    for target in sorted(set(dead)):
        print(
            f"docs index: {shown(index)} links {shown(target)}, which does not exist",
            file=sys.stderr,
        )

    if unlinked or dead:
        print(
            f"docs index: {len(unlinked)} unlinked, {len(dead)} dead of {len(pages)} files",
            file=sys.stderr,
        )
        return 1

    print(f"docs index: {len(pages)} files under docs/, all linked from the index")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
