#!/usr/bin/env python3
"""Fail when a commit in the range being pushed is not authored by the owner.

`CONTRIBUTING.md` requires every commit that lands here to carry the owner's
GitHub identity, and names the cost of getting it wrong: a wrong author address
credits the work to a stranger's profile, and the nine commits from 28 December
2026 under `omar@users.noreply.github.com` are on that stranger's contributors
page now. Nothing read the author field, so by this repository's own rule - a
rule that is not enforced by a script in CI is not a rule - it was advice with a
requirement's wording. This is the script.

What it reads: the author email of every commit in the merge-base range against
the branch being pushed to, and nothing else. Not the committer field, because a
merge commit created by GitHub's web interface has GitHub as its committer and
the owner as its author, which is correct.

What it accepts:

- `146740407+omarabdhkem@users.noreply.github.com` and
  `322923030+m7xdev@users.noreply.github.com` - the numeric noreply form of each
  of the owner's two GitHub accounts. The numeric form is required because it is
  the account's id rather than its name: a name can be mistyped into somebody
  else's account and an id cannot.
- a bot's own address, `... [bot]@users.noreply.github.com`. A bot cannot author
  as the owner, and a bot's own address is the correct attribution for its work.
  The exemption is the address form, not a list of bots that would go stale.

Everything else fails, including the plain `username@users.noreply.github.com`
form that 45 older commits carry at `6dc2ae1`: those are history and stay as
they are, and the rule applies to what is pushed from now on.

The range, in order of preference:

1. `$COMMIT_IDENTITY_BASE`, when set - a commit or a ref to diff from.
2. `origin/$GITHUB_BASE_REF` on a pull request, which is what CI sets.
3. `origin/main`, then `main`, then `origin/HEAD`.

**A shallow clone is refused too**, because a truncated history cannot say what is
being pushed: the range looks empty and the check would pass by not looking.

**When no base resolves, this exits 1 rather than passing.** A check that skips
itself when it cannot see the history is the check that this repository has
already been bitten by: `scripts/check-version.py` refuses to pass on a shallow
checkout with no tags for the same reason. The message names the variable to set.

Usage: scripts/check-commit-identity.py [--base REF] [--repo .]
Exit status is 1 when a commit in the range carries a wrong author address, or
when the range cannot be determined.
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys

# The owner's two GitHub accounts, in the numeric noreply form GitHub maps to an
# account id. One line to change if an account changes.
OWNER = (
    "146740407+omarabdhkem@users.noreply.github.com",
    "322923030+m7xdev@users.noreply.github.com",
)

# A bot's own address. `renovate[bot]`, `dependabot[bot]` and
# `github-actions[bot]` all take this shape.
BOT = re.compile(r"\[bot\]@users\.noreply\.github\.com$", re.IGNORECASE)


def git(repo: str, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", "-C", repo, *args],
        capture_output=True,
        text=True,
        check=False,
    )


def resolves(repo: str, ref: str) -> bool:
    return git(repo, "rev-parse", "--verify", "--quiet", ref + "^{commit}").returncode == 0


def find_base(repo: str, explicit: str | None) -> tuple[str | None, str]:
    """The base commit to diff from, and how it was found."""
    if explicit:
        return (explicit if resolves(repo, explicit) else None), f"--base {explicit}"
    if os.environ.get("COMMIT_IDENTITY_BASE"):
        ref = os.environ["COMMIT_IDENTITY_BASE"]
        return (ref if resolves(repo, ref) else None), f"COMMIT_IDENTITY_BASE={ref}"
    base_ref = os.environ.get("GITHUB_BASE_REF", "").strip()
    if base_ref:
        ref = f"origin/{base_ref}"
        return (ref if resolves(repo, ref) else None), f"GITHUB_BASE_REF={base_ref}"
    for ref in ("origin/main", "main", "origin/HEAD"):
        if resolves(repo, ref):
            return ref, f"the first of origin/main, main, origin/HEAD that resolves ({ref})"
    return None, "no candidate ref resolved"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", default=None, help="commit or ref to diff from")
    parser.add_argument("--repo", default=".", help="repository root")
    args = parser.parse_args()

    shallow = git(args.repo, "rev-parse", "--is-shallow-repository")
    if shallow.returncode == 0 and shallow.stdout.strip() == "true":
        print(
            "commit identity: this is a shallow clone, so the range being pushed is "
            "truncated and the author field cannot be read for all of it.",
            file=sys.stderr,
        )
        print(
            "commit identity: refusing to pass rather than skipping. Unshallow first "
            "(`git fetch --unshallow`), or check out with full history.",
            file=sys.stderr,
        )
        return 1

    base, how = find_base(args.repo, args.base)
    if base is None:
        print(
            "commit identity: cannot determine the range being pushed "
            f"({how}), so the author field cannot be read.",
            file=sys.stderr,
        )
        print(
            "commit identity: refusing to pass rather than skipping. Fetch the branch "
            "being pushed to (`git fetch origin main`) or set COMMIT_IDENTITY_BASE.",
            file=sys.stderr,
        )
        return 1

    merge_base = git(args.repo, "merge-base", base, "HEAD")
    if merge_base.returncode != 0:
        print(
            f"commit identity: `git merge-base {base} HEAD` failed, so the range is "
            "unknown:",
            file=sys.stderr,
        )
        print(merge_base.stderr.strip(), file=sys.stderr)
        return 1
    base_commit = merge_base.stdout.strip()

    log = git(args.repo, "log", "--format=%H%x09%ae%x09%s", f"{base_commit}..HEAD")
    if log.returncode != 0:
        print("commit identity: `git log` failed:", file=sys.stderr)
        print(log.stderr.strip(), file=sys.stderr)
        return 1

    commits = [line.split("\t", 2) for line in log.stdout.splitlines() if line.strip()]
    if not commits:
        print(
            f"commit identity: no commits between {base_commit[:12]} and HEAD, "
            "nothing to check"
        )
        return 0

    bad: list[tuple[str, str, str]] = []
    for sha, address, subject in commits:
        if address in OWNER or BOT.search(address):
            continue
        bad.append((sha, address, subject))

    if bad:
        for sha, address, subject in bad:
            print(
                f"commit identity: {sha[:12]} is authored by {address}, "
                f"which is not the owner: {subject}",
                file=sys.stderr,
            )
        print(
            f"commit identity: {len(bad)} of {len(commits)} commit(s) between "
            f"{base_commit[:12]} and HEAD carry an author address that is not the "
            "owner's.",
            file=sys.stderr,
        )
        print(
            "commit identity: set it with `git config user.email "
            f"{OWNER[0]}` and re-author those commits before pushing.",
            file=sys.stderr,
        )
        return 1

    print(
        f"commit identity: {len(commits)} commit(s) between {base_commit[:12]} and "
        f"HEAD, all authored by the owner (base: {base})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
