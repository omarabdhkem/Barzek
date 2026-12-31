#!/usr/bin/env python3
"""Fail when a built artifact is not strictly newer than the sources it came from.

Cargo decides freshness from mtimes, and an edit that lands in the same second
as a build can look older than the build: the artifact is then reused and a run
prints the previous edit's result. Cleaning does not always clear it, because
the fingerprint and the artifact can both be rewritten inside that second.

The comparison here is the one cargo should have made: every source file under
the tree is stat'ed, and every artifact the build reported must be strictly
newer than the newest of them. A same-second tie counts as stale, because a tie
cannot prove which came first.

Usage:
    cargo test --workspace --locked --no-run --message-format=json > build.json
    scripts/check-artifact-freshness.py --build-log build.json [--root .]
"""
import argparse
import json
import os
import sys

SOURCE_SUFFIXES = (".rs",)
SOURCE_NAMES = ("Cargo.toml", "Cargo.lock", "build.rs")


def source_files(root):
    for directory, subdirectories, names in os.walk(root):
        subdirectories[:] = [
            name
            for name in subdirectories
            if name not in (".git", "target", "node_modules")
        ]
        for name in names:
            if name.endswith(SOURCE_SUFFIXES) or name in SOURCE_NAMES:
                yield os.path.join(directory, name)


def executables(build_log):
    found = []
    with open(build_log, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if not line.startswith("{"):
                continue
            try:
                message = json.loads(line)
            except json.JSONDecodeError:
                continue
            executable = message.get("executable")
            if isinstance(executable, str) and executable:
                found.append(executable)
    return found


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--build-log", required=True)
    parser.add_argument("--root", default=".")
    arguments = parser.parse_args()

    newest = (float("-inf"), "")
    for path in source_files(arguments.root):
        try:
            stamp = os.stat(path).st_mtime
        except OSError:
            continue
        if stamp > newest[0]:
            newest = (stamp, path)

    artifacts = executables(arguments.build_log)
    if not artifacts:
        print(
            "ARTIFACT FRESHNESS: the build log named no executable, so nothing "
            "was checked. Refusing to report a green run over an unverified build.",
            file=sys.stderr,
        )
        return 1

    stale = []
    for artifact in artifacts:
        try:
            stamp = os.stat(artifact).st_mtime
        except OSError as error:
            stale.append(f"{artifact}: cannot be stat'ed ({error})")
            continue
        if stamp <= newest[0]:
            stale.append(
                f"{artifact}: built at {stamp:.3f}, not newer than "
                f"{newest[1]} at {newest[0]:.3f}"
            )

    if stale:
        print("ARTIFACT FRESHNESS: a stale artifact would run:", file=sys.stderr)
        for line in stale:
            print(f"  {line}", file=sys.stderr)
        print(
            "A tie means the edit and the build landed in the same second, which "
            "cannot prove which came first. Rebuild with a distinct mtime.",
            file=sys.stderr,
        )
        return 1

    print(f"ARTIFACT FRESHNESS: {len(artifacts)} artifacts newer than {newest[1]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
