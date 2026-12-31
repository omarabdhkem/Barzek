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

Rule 4 compares the whole string, tag minus its leading `v`, against the
workspace version. It is deliberately not a comparison of the numeric core: a
core comparison would let `v1.0.0-rc.1` pass as equal to `1.0.0`, and a release
candidate the tree calls the final release is the same class of drift this
script exists to catch. A tag carrying a label therefore requires the version to
carry the same label, which is what `docs/OWNER.md`'s decided version form means
by "the tag and the crate version the same".

Rule 5 reads the newest two tags and checks the **step** between them: a version
may only increase, and only in one of the three legal steps semver defines - a
patch bump, a minor bump that resets patch to 0, or a major bump that resets both.
A pre-release on the same core moves between labels instead. Anything else fails.

What rule 5 deliberately does not do is judge whether a change was breaking. That
cannot be computed from a diff, and a checker that guessed would be wrong often
enough that people route around it. It enforces the part that is mechanical: the
number never skips a kind of step, and never goes backwards. So `1.0.0` to `1.2.0`
fails, `1.0.0` to `2.1.0` fails, `1.2.0` to `1.1.0` fails, and `1.0.0` to `1.0.1`,
`1.0.1` to `1.1.0`, `1.1.0` to `2.0.0` all pass.

Only the newest tag is read for rule 4, so the historical `-alpha` tags do not matter here:
they record releases made before this check existed, and their labels live in
`CHANGELOG.md`. A version ahead of the newest tag is a failure too - the release
that sets it has not been tagged, so either the tag or the bump is missing.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "Cargo.toml"
INHERITS = re.compile(r"^version\.workspace\s*=\s*true", re.MULTILINE)


def run(command: list[str]) -> str:
    result = subprocess.run(command, capture_output=True, text=True, cwd=ROOT)
    if result.returncode != 0:
        sys.exit(f"{' '.join(command)} failed:\n{result.stderr}")
    return result.stdout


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


NUMBER = re.compile(r"^(\d+)\.(\d+)\.(\d+)(?:-(.+))?$")


def parse(tag: str) -> tuple[int, int, int, str]:
    text = tag.removeprefix("v")
    match = NUMBER.match(text)
    if not match:
        sys.exit(
            f"tag {tag} is not a version of the form X.Y.Z or X.Y.Z-label; "
            "this check cannot compare steps it cannot parse"
        )
    return int(match.group(1)), int(match.group(2)), int(match.group(3)), match.group(4) or ""


def legal_step(previous: str, newest: str) -> str | None:
    """Why the step from `previous` to `newest` is not one of semver's three."""
    major, minor, patch, label = parse(previous)
    next_major, next_minor, next_patch, next_label = parse(newest)
    if (next_major, next_minor, next_patch) == (major, minor, patch):
        if next_label == label:
            return "the two tags carry the same version"
        return None  # a move between pre-release labels on the same core
    if next_major == major and next_minor == minor and next_patch == patch + 1:
        return None
    if next_major == major and next_minor == minor + 1 and next_patch == 0:
        return None
    if next_major == major + 1 and next_minor == 0 and next_patch == 0:
        return None
    return (
        f"{newest} does not follow {previous} in any of semver's three steps: a "
        "patch bump, a minor bump that resets patch to 0, or a major bump that "
        "resets both"
    )


def check_step() -> None:
    tags = run(["git", "tag", "--list", "v*", "--sort=-v:refname"]).split()
    if len(tags) < 2:
        return
    problem = legal_step(tags[1], tags[0])
    if problem:
        sys.exit(f"version step: {problem}")


def main() -> int:
    version = workspace_version()
    member_versions(version)
    tag = newest_tag()
    if version != tag.removeprefix("v"):
        sys.exit(
            f"workspace version {version} does not match the newest tag {tag}; "
            "set [workspace.package] version to the tag without its v, or tag the "
            "release that sets it"
        )
    check_step()
    print(f"version: {version}, newest tag: {tag}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
