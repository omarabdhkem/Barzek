#!/usr/bin/env python3
"""Fail when the committed census and a fresh measurement disagree.

`docs/COVERAGE.md` carries the five-library census: functions lowered per package,
and the total over the pinned corpus. `scripts/blocker-report.py` produces it, and
until now nothing recomputed it. A decode change that moved a function from
blocked to lowered moved no number that any gate compared: the step called
"decoder coverage" measures a committed fixture that is already 30 of 30 words and
only fails when the count drops, and the census was a figure in a document that
nobody re-measured. Two numbers called coverage, one a floor that cannot fall and
one a census that is never taken.

This closes the second. It compares the totals a run of `blocker-report.py` just
produced against `scripts/census.lock`, per library and in total, and fails when
they differ - naming the library, the old value and the new one. A crossing from
blocked to lowered is then a reviewed change: the pull request that causes it
updates the lock and the page, and the next reader can see which function moved.

The lock is not a target and not a floor. It is the last measured value, written
down where a change to it has to be committed.

Usage, in the corpus job and locally:

  python3 scripts/blocker-report.py --library ... --json-out /tmp/blocker-report.json
  python3 scripts/check-census.py --report /tmp/blocker-report.json

  # after a deliberate measurement of a change that moved the census
  python3 scripts/check-census.py --report /tmp/blocker-report.json --write

When the lock does not exist, the check prints the measurement and passes once,
exactly as `scripts/fault-parity.lock` does: a new check cannot be required on the
day it is added, and a file committed with guessed numbers would be worse than no
file at all. Commit the lock from a run whose numbers this script printed.
"""

import argparse
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
LOCK = ROOT / "scripts" / "census.lock"


def read_report(path):
    report = json.loads(pathlib.Path(path).read_text())
    libraries = report.get("libraries")
    total = report.get("total")
    if not isinstance(libraries, list) or not isinstance(total, dict):
        raise SystemExit(f"{path}: not a blocker-report: no libraries array or no total")
    rows = {}
    for library in libraries:
        name = library.get("name") or library.get("library")
        if not isinstance(name, str):
            raise SystemExit(f"{path}: a library row carries no name: {library!r}")
        rows[name] = {"functions": library["functions"], "lowered": library["lowered"]}
    rows["total"] = {"functions": total["functions"], "lowered": total["lowered"]}
    return rows


def read_lock(path):
    values = {}
    for line in pathlib.Path(path).read_text().splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        name, _, rest = line.partition("\t")
        functions, _, lowered = rest.partition("\t")
        values[name.strip()] = {"functions": int(functions), "lowered": int(lowered)}
    return values


def write_lock(path, rows):
    lines = [
        "# The five-library census, as last measured.",
        "#",
        "# Written by scripts/check-census.py --write from a run of",
        "# scripts/blocker-report.py over the packages pinned in scripts/corpus.lock.",
        "# The corpus job recomputes it and fails when a value differs, so a function",
        "# that crosses from blocked to lowered is a reviewed change to this file and",
        "# to docs/COVERAGE.md rather than a number that quietly moves.",
        "#",
        "# library\tfunctions\tlowered",
    ]
    for name in sorted(rows):
        lines.append(f"{name}\t{rows[name]['functions']}\t{rows[name]['lowered']}")
    pathlib.Path(path).write_text("\n".join(lines) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--report", required=True,
                        help="the JSON a blocker-report run just wrote")
    parser.add_argument("--lock", default=str(LOCK),
                        help="the committed census; scripts/census.lock by default")
    parser.add_argument("--write", action="store_true",
                        help="write the lock from this measurement instead of comparing")
    args = parser.parse_args()

    rows = read_report(args.report)
    if args.write:
        write_lock(args.lock, rows)
        print(f"wrote {args.lock} from {args.report}")
        return 0

    lock_path = pathlib.Path(args.lock)
    if not lock_path.exists():
        print(f"no census lock at {lock_path}: this run cannot compare its census against one.")
        for name in sorted(rows):
            print(f"  {name:<22}{rows[name]['lowered']:>9} of {rows[name]['functions']:>8} lowered")
        print("commit the lock from a run that printed these numbers:")
        print(f"  python3 scripts/check-census.py --report {args.report} --write")
        return 0

    committed = read_lock(lock_path)
    differences = []
    for name in sorted(rows):
        was = committed.get(name)
        now = rows[name]
        if was is None:
            differences.append(f"{name}: not in the lock, measured {now['lowered']} of {now['functions']}")
        elif was != now:
            differences.append(
                f"{name}: lowered {was['lowered']} of {was['functions']}, now "
                f"{now['lowered']} of {now['functions']} "
                f"({now['lowered'] - was['lowered']:+d} functions)")
    for name in sorted(set(committed) - set(rows)):
        differences.append(f"{name}: in the lock, absent from this measurement")

    if differences:
        print("the census moved:", file=sys.stderr)
        for line in differences:
            print(f"  {line}", file=sys.stderr)
        print(
            "a function crossing from blocked to lowered is a reviewed change: update\n"
            "scripts/census.lock and docs/COVERAGE.md in the pull request that caused it,\n"
            "with the function's name, so the next reader can see which one moved",
            file=sys.stderr)
        return 1

    total = rows["total"]
    print(f"census matches the lock: {total['lowered']} of {total['functions']} lowered, "
          f"{len(rows) - 1} libraries")
    return 0


if __name__ == "__main__":
    sys.exit(main())
