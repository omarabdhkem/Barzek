#!/usr/bin/env python3
"""Check that `scripts/programs.lock` is a lock and not a wish list.

A row that cannot be verified is worse than no row: it looks pinned and is not.
So every row must name an `https` URL, a size, a 64-hex SHA-256 for the package,
and - for a program - a member and a 64-hex SHA-256 for the binary inside it.
"""

import re
import sys

LOCK = "scripts/programs.lock"
HEX = re.compile(r"^[0-9a-f]{64}$")
KINDS = {"library", "program"}


def main():
    problems = []
    seen = set()
    count = 0
    for number, line in enumerate(open(LOCK), start=1):
        line = line.rstrip("\n")
        if not line or line.startswith("#"):
            continue
        fields = line.split("\t")
        if len(fields) != 8:
            problems.append(f"{LOCK}:{number}: {len(fields)} fields, expected 8")
            continue
        kind, package, version, url, size, sha, member, binary_sha = fields
        count += 1
        if kind not in KINDS:
            problems.append(f"{LOCK}:{number}: kind {kind!r} is not one of {sorted(KINDS)}")
        if package in seen:
            problems.append(f"{LOCK}:{number}: {package} appears twice")
        seen.add(package)
        if not url.startswith("https://"):
            problems.append(f"{LOCK}:{number}: url is not https")
        if not size.isdigit():
            problems.append(f"{LOCK}:{number}: size {size!r} is not a byte count")
        if not HEX.match(sha):
            problems.append(f"{LOCK}:{number}: package sha256 is not 64 hex characters")
        if kind == "program":
            if member == "-":
                problems.append(f"{LOCK}:{number}: a program names no member to verify")
            elif not HEX.match(binary_sha):
                problems.append(f"{LOCK}:{number}: binary sha256 is not 64 hex characters")
        elif binary_sha != "-":
            problems.append(f"{LOCK}:{number}: a library should not carry a binary sha256")
    if problems:
        print("\n".join(problems), file=sys.stderr)
        return 1
    print(f"{count} rows: every one names an https url, a size and its checksums")
    return 0


if __name__ == "__main__":
    sys.exit(main())
