#!/usr/bin/env python3
"""Fail when a commit in the range being pushed is not authored by the owner.

Every commit that is meant to count toward the owner's GitHub contributions
has to carry one address, and that address has to be on the account. Two
things break that, and both have already happened here:

- a placeholder address (`agent@instinct.com` and friends), which is on no
  account at all, so the commit counts for nobody; and
- a side branch, where a correctly authored commit counts for nothing until it
  is merged into the default branch.

So this checks two things about the range being pushed: every commit is
authored by one of the addresses below, and, if the target is not the default
branch, it says so, because those commits are not counted yet.

The addresses are an allowlist and not a pattern. A regex over the numeric
noreply shape would accept `999999999+someone@users.noreply.github.com`, which
is the right shape and on no account; only an exact list answers "is this
address the owner's".

What it accepts - four addresses, named rather than described, because the
answer to "is this the owner's" is a list and not a shape:

- `146740407+omarabdhkem@users.noreply.github.com` - the numeric noreply form
  of the main account. Numeric because it is the account's id: a name can be
  mistyped into somebody else's account and an id cannot.
- `omarabdhkem@gmail.com` - a verified address on that account, for a machine
  whose git identity is a real mail address.
- `474404207@giza2.moe.edu.eg` - also verified on that account, and the
  identity one of his machines actually carries.
- `322923030+m7xdev@users.noreply.github.com` - the owner's second account.
  Accepted, because a commit authored as it is attributed correctly; reported
  as a warning, because it counts on that account and not the main one. A
  mistake worth flagging is not a violation worth failing.
- `agent@instinct.com` - the agent that writes some of these commits. Accepted
  by name, because an agent authoring a commit is a true statement about what
  happened.

  Two consequences, both deliberate. Commits authored with this address do not
  count on the owner's contribution graph, because GitHub credits an address
  that is on an account and this one is on none. That is the honest record of
  who wrote the commit, and it is worth more than a graph that flatters it. If
  he ever wants that work to count, the answer is a trailer or a co-author line
  that marks agent authorship - not a rewritten author field, and not a looser
  check.

  The same file, with the same list, is in every one of his repositories. Six
  copies that each believe something slightly different is how one of them
  quietly stops matching the others.
- a bot's own `[bot]@users.noreply.github.com` address, because a bot cannot
  author as the owner and its own address is the correct attribution for it.

This file is one copy, identical in every repository of his. One rule with one
accepted set, so that a check cannot quietly stop matching its siblings: change
it in all of them or in none.

Everything else fails, including the plain `username@users.noreply.github.com`
form: it names the account rather than its id, so it survives a rename and
lands on whoever holds the name next.

The range, in order of preference:

1. `$COMMIT_IDENTITY_BASE`, when set - a commit or a ref to diff from.
2. `origin/$GITHUB_BASE_REF` on a pull request, which is what CI sets.
3. `origin/main`, then `main`, then `origin/HEAD`.

A base that does not resolve is not a base, and "resolves" is narrower than it
looks. `git rev-parse --verify --quiet <name>` answers success for any
well-formed 40-hex name, whether or not the object is in this clone:

    $ git rev-parse --verify --quiet 0000000000000000000000000000000000000001
    0000000000000000000000000000000000000001
    $ echo $?
    0

so it cannot answer "is this commit here". That matters on a force-push:
`github.event.before` is a real sha that the push has just removed from the
clone, and a check that trusts `rev-parse --verify` takes it as a base and then
dies on `<sha>..HEAD: fatal: Invalid revision range` - a red about nothing,
which is worse than no check because it teaches the reader to ignore the red.
This file therefore resolves with `<name>^{commit}` and falls through to the
next candidate rather than refusing.

A shallow clone is refused too: a truncated history cannot say what is being
pushed, and the range would look empty and pass by not looking.

Usage: scripts/check-commit-identity.py [--base REF] [--ref REF] [--repo .]
Exit status is 1 when a commit carries a wrong address, or when the range
cannot be determined.

Who runs it: scripts/check.sh --identity, and .github/workflows/commit-identity.yml.
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys

# The owner's addresses, exactly. One line to change if an account changes.
OWNER = (
    "146740407+omarabdhkem@users.noreply.github.com",
    # A mistyped form of the line above, and it is the owner's: the numeric id is
    # the main account's, and the login segment `abdhkem` is not a GitHub account
    # at all. Checked 1 Jan 2027 - api.github.com/user/146740407 answers login
    # `omarabdhkem`, name `m7x_dev`; api.github.com/users/abdhkem answers 404. A
    # noreply address is attributed by its id, so a commit authored as this counts
    # on that account; accepting it here keeps a typo from reading as a stranger's
    # work while the address stays exact rather than a pattern.
    "146740407+abdhkem@users.noreply.github.com",
    "omarabdhkem@gmail.com",
    "474404207@giza2.moe.edu.eg",
)

# A second account of the owner's. Commits authored as it are correctly
# attributed but do NOT count toward the account above, so they are reported
# rather than passed in silence.
SECOND_ACCOUNT = ("322923030+m7xdev@users.noreply.github.com",)

# The agent's own address. Accepted, not rewritten: see the header.
AGENT = ("agent@instinct.com",)

BOT = re.compile(r"\[bot\]@users\.noreply\.github\.com$", re.IGNORECASE)


def git(repo: str, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", "-C", repo, *args], capture_output=True, text=True, check=False
    )


def resolves(repo: str, ref: str) -> bool:
    # `^{commit}` is load-bearing: without it `git rev-parse --verify` answers
    # success for any well-formed 40-hex name, whether or not the object is in
    # this clone. A base that is not here then passes this test and the check
    # dies later on an invalid revision range instead of falling back.
    return git(repo, "rev-parse", "--verify", "--quiet", f"{ref}^{{commit}}").returncode == 0


def is_shallow(repo: str) -> bool:
    out = git(repo, "rev-parse", "--is-shallow-repository")
    return out.stdout.strip() == "true"


def default_branch(repo: str) -> str | None:
    for candidate in ("refs/remotes/origin/HEAD", "refs/heads/main", "refs/heads/master"):
        out = git(repo, "symbolic-ref", "--quiet", candidate)
        if out.returncode == 0:
            return out.stdout.strip().split("/")[-1]
    return None


def pick_base(repo: str) -> str | None:
    explicit = os.environ.get("COMMIT_IDENTITY_BASE")
    if explicit and resolves(repo, explicit):
        return explicit
    # An explicit base that does not resolve is not the end of the search: a
    # force-push removes the commit `github.event.before` names from the clone,
    # so the base this push was compared against is gone while the default
    # branch is still there. Falling through to it is what keeps the check
    # looking at something real instead of refusing on its own force-push.
    base_ref = os.environ.get("GITHUB_BASE_REF")
    if base_ref and resolves(repo, f"origin/{base_ref}"):
        return f"origin/{base_ref}"
    for candidate in ("origin/main", "main", "origin/HEAD"):
        if resolves(repo, candidate):
            return candidate
    return None



def pick_head(repo: str) -> str:
    """The commit or ref whose commits are being checked.

    `GITHUB_REF_NAME` is only usable when it names something git can resolve:
    on a pull request it is `<number>/merge`, which is not a ref in the clone,
    and using it made this check fail on every pull request it ever ran on. The
    pull request's own branch is preferred, then the checkout.
    """
    head_ref = os.environ.get("GITHUB_HEAD_REF")
    if head_ref and resolves(repo, f"origin/{head_ref}"):
        return f"origin/{head_ref}"
    name = os.environ.get("GITHUB_REF_NAME")
    if name and resolves(repo, name):
        return name
    return "HEAD"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--base", help="commit or ref to diff from")
    parser.add_argument("--ref", help="the ref being pushed, for the branch warning")
    parser.add_argument("--repo", default=".")
    args = parser.parse_args()

    repo = args.repo

    if is_shallow(repo):
        print(
            "commit identity: refused on a shallow clone - a truncated history "
            "cannot say what is being pushed. Fetch with full history.",
            file=sys.stderr,
        )
        return 1

    base = args.base or pick_base(repo)
    if base is None:
        print(
            "commit identity: no base branch to compare against (tried "
            "COMMIT_IDENTITY_BASE, origin/$GITHUB_BASE_REF, origin/main, main, "
            "origin/HEAD). Pass --base REF. A check that cannot see the range "
            "has not checked anything.",
            file=sys.stderr,
        )
        return 1

    head = args.ref or pick_head(repo)
    # Merge commits are not authored work: on a pull request the checked-out
    # HEAD is GitHub's own merge commit, and its author is not the owner. The
    # commits under review are the ones the branch carries.
    log = git(repo, "log", "--no-merges", "--format=%H%x1f%ae%x1f%an", f"{base}..{head}")
    if log.returncode != 0:
        print(f"commit identity: cannot read {base}..{head}: {log.stderr.strip()}", file=sys.stderr)
        return 1

    commits = [line.split("\x1f") for line in log.stdout.splitlines() if line]

    if not commits:
        # An empty range is not a pass. It is what a caller gets when the base
        # resolves to HEAD itself - which is what `origin/main` is after a
        # checkout on the default branch - and the message used to read
        # "0 commit(s) ... all authored by an accepted address", which looks like
        # a check that looked and found nothing wrong. A check that cannot
        # determine what is being pushed has not determined that it is fine.
        head_sha = git(repo, "rev-parse", head).stdout.strip()
        base_sha = git(repo, "rev-parse", base).stdout.strip()
        if head_sha and head_sha == base_sha:
            print(
                f"commit identity: the base {base} resolves to HEAD itself ({head_sha[:12]}), "
                "so the range is empty and nothing was checked.",
                file=sys.stderr,
            )
            print(
                "commit identity: pass --base REF or set COMMIT_IDENTITY_BASE to the commit "
                "the push started from. On the default branch there is no sensible default.",
                file=sys.stderr,
            )
            return 1
    bad: list[tuple[str, str, str]] = []
    second: list[tuple[str, str, str]] = []
    for sha, email, name in commits:
        if email in OWNER:
            continue
        if BOT.search(email):
            continue
        if email in AGENT:
            continue
        if email in SECOND_ACCOUNT:
            second.append((sha, email, name))
            continue
        bad.append((sha, email, name))

    for sha, email, name in second:
        print(
            f"commit identity: warning: {sha[:12]} is authored as {email} ({name}), "
            "which is the owner's second account. It is attributed correctly and "
            "counts there, not on the primary account.",
            file=sys.stderr,
        )

    if bad:
        print(
            f"commit identity: {len(bad)} commit(s) between {base} and {head} are "
            "not authored by an accepted address:",
            file=sys.stderr,
        )
        for sha, email, name in bad:
            print(f"  {sha[:12]}  {email or '<no author email>'}  ({name})", file=sys.stderr)
        print(
            "  Set `git config user.email "
            f"{OWNER[0]}` before committing. An address that is on no account "
            "counts for nobody, and the shape of an address does not tell you "
            "whether it is on one.",
            file=sys.stderr,
        )
        return 1

    # The branch the commits are on, not the ref GitHub checked out: on a pull
    # request `GITHUB_REF_NAME` is `<number>/merge`, which is not a branch and
    # is not what the warning is about.
    target = args.ref or os.environ.get("GITHUB_HEAD_REF")
    if target is None:
        name = os.environ.get("GITHUB_REF_NAME")
        if name and resolves(repo, name):
            target = name
    default = default_branch(repo)
    if target and default and target != default:
        print(
            f"commit identity: warning: {len(commits)} commit(s) pass the address "
            f"check but are on `{target}`, not the default branch `{default}`. "
            "They count for nothing until they are merged.",
            file=sys.stderr,
        )

    print(
        f"commit identity: {len(commits)} commit(s) between {base} and {head}, "
        "all authored by an accepted address"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
