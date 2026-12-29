#!/usr/bin/env python3
"""Check that the workspace version agrees with the newest release tag.

The version used to live in two crate manifests and nowhere else, so it drifted
from the tags: the tree said 0.6.0 under a v1.0.0 tag for four days, and nothing
failed. This script is the check that would have failed.

It reads the version from one place, `[workspace.package] version` in the root
manifest, and fails when any of four things is true:

1. the root manifest has no `[workspace.package] version`;
2. a member crate does not inherit it (`version.workspace = true`), which is how
   a second copy of the number gets back in;
3. `cargo metadata` reports a different version for any workspace member, which
   catches a crate that inherits and then overrides;
4. the numeric core of the version differs from the numeric core of the newest
   `v*` tag.

Rule 4 compares the core and not the whole string because a tag may carry a
pre-release suffix the crates do not: `v0.6.0-alpha` is the release of 0.6.0
with a label on it, and the label is recorded in `CHANGELOG.md`, not in Cargo.
A version that is ahead of the newest tag is a failure too - the release that
sets it has not been tagged, so either the tag or the bump is missing.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "Cargo.toml"
CORE = re.compile(r"^(\d+)\.(\d+)\.(\d+)")
INHERITS = re.compile(r"^version\.workspace\s*=\s*true", re.MULTILINE)


def run(command: list[str]) -> str:
    result = subprocess.run(command, capture_output=True, text=True, cwd=ROOT)
    if result.returncode != 0:
        sys.exit(f"{' '.join(command)} failed:\n{result.stderr}")
    return result.stdout


def core(text: str) -> tuple[int, int, int]:
    match = CORE.match(text.strip().lstrip("v"))
    if not match:
        sys.exit(f"not a version: {text!r}")
    return tuple(int(part) for part in match.groups())


def workspace_version() -> str:
    text = MANIFEST.read_text()
    try:
        section = text.split("[workspace.package]", 1)[1].split("\n[", 1)[0]
    except IndexError:
        sys.exit("Cargo.toml has no [workspace.package] section")
    for line in section.splitlines():
        if line.strip().startswith("version"):
            return line.split("=", 1)[1].strip().strip('"')
    sys.exit("[workspace.package] has no version, so there is one number to read")


def member_versions(version: str) -> None:
    metadata = json.loads(run(["cargo", "metadata", "--format-version", "1", "--no-deps"]))
    members = {package["name"]: package["version"] for package in metadata["packages"]}
    wrong = {name: found for name, found in members.items() if found != version}
    if wrong:
        sys.exit(
            f"workspace version is {version} but cargo metadata reports {wrong}; "
            "a member crate is overriding it"
        )
    for manifest in sorted(ROOT.glob("crates/*/Cargo.toml")):
        # Anchored at the start of a line, because `rust-version.workspace = true`
        # contains `version.workspace = true` as a substring: an unanchored
        # search passes on the line that makes a crate's MSRV inherit, which is
        # not the version. The first draft of this check did exactly that.
        if not INHERITS.search(manifest.read_text()):
            sys.exit(f"{manifest.relative_to(ROOT)} does not inherit the workspace version")
    print("members: " + ", ".join(f"{name} {found}" for name, found in sorted(members.items())))


def newest_tag() -> str:
    tags = run(["git", "tag", "--list", "v*", "--sort=-v:refname"]).split()
    if not tags:
        sys.exit("no v* tag in this checkout; fetch tags before running this check")
    return tags[0]


def main() -> int:
    version = workspace_version()
    member_versions(version)
    tag = newest_tag()
    if core(version) != core(tag):
        sys.exit(
            f"workspace version {version} does not match the newest tag {tag}; "
            "set [workspace.package] version, or tag the release that sets it"
        )
    print(f"version: {version}, newest tag: {tag}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
