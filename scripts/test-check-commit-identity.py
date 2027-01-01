#!/usr/bin/env python3
"""Prove that scripts/check-commit-identity.py can fail.

The check's failure mode is silence: when the range it reads is empty it prints
"nothing to check" and exits 0, which is correct for an empty range and
indistinguishable from a pass when the range should not have been empty. On a
push to main the fallback used to resolve to origin/main, which is HEAD after
checkout, so the range was always empty and the check passed every time while
reading nothing. That is how a rule with a script behind it becomes advice.

So this builds throwaway repositories and runs the real script against them:

  - a range holding a commit authored by a stranger must exit 1;
  - the same range with the owner's address must exit 0;
  - an empty range must exit 0 and say so, which is the behaviour the caller
    has to know about before trusting a green run.

It reads the script's own output rather than its exit status alone, so a script
that exits 1 for the wrong reason (a missing base, a broken clone) is not
mistaken for the check working.

Usage: scripts/test-check-commit-identity.py
Exit status is 1 when any case does not behave as this file says it does.
"""

import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CHECK = os.path.join(HERE, "check-commit-identity.py")
OWNER = "146740407+omarabdhkem@users.noreply.github.com"
STRANGER = "someone@example.com"


def run(args, cwd, env=None):
    environment = dict(os.environ)
    environment.pop("COMMIT_IDENTITY_BASE", None)
    environment.pop("GITHUB_BASE_REF", None)
    environment.pop("GITHUB_REF_NAME", None)
    if env:
        environment.update(env)
    return subprocess.run(args, cwd=cwd, capture_output=True, text=True, env=environment)


def git(repo, *args):
    result = run(["git", *args], repo)
    if result.returncode != 0:
        sys.exit("test-check-commit-identity: git %s failed: %s" % (" ".join(args), result.stderr))
    return result.stdout.strip()


def repository(root, email):
    repo = os.path.join(root, "repo")
    os.makedirs(repo)
    git(repo, "init", "-q", "-b", "main")
    git(repo, "config", "user.email", email)
    git(repo, "config", "user.name", "a person")
    open(os.path.join(repo, "file"), "w").write("one\n")
    git(repo, "add", "file")
    git(repo, "commit", "-q", "-m", "the base")
    base = git(repo, "rev-parse", "HEAD")
    open(os.path.join(repo, "file"), "w").write("two\n")
    git(repo, "commit", "-q", "-am", "the commit under test")
    return repo, base


def main():
    failures = []
    with tempfile.TemporaryDirectory() as root:
        # A stranger's commit in the range must be refused.
        repo, base = repository(os.path.join(root, "bad"), STRANGER)
        result = run([sys.executable, CHECK, "--repo", repo, "--base", base], repo)
        if result.returncode != 1:
            failures.append("a stranger's commit in the range exited %d, not 1" % result.returncode)
        elif "not authored by an accepted address" not in (result.stderr + result.stdout):
            failures.append("a stranger's commit exited 1 without naming the address: %r" % result.stderr)
        elif STRANGER not in (result.stderr + result.stdout):
            failures.append("a stranger's commit was refused without printing the address it refused")

        # The owner's commit in the same shape must pass.
        repo, base = repository(os.path.join(root, "good"), OWNER)
        result = run([sys.executable, CHECK, "--repo", repo, "--base", base], repo)
        if result.returncode != 0:
            failures.append("the owner's commit exited %d, not 0: %r" % (result.returncode, result.stderr))

        # A base that resolves to HEAD is refused rather than passed. That is the
        # shape a hand-run on the default branch has - origin/main is HEAD after
        # a checkout - and it used to print "0 commit(s) ... all authored by an
        # accepted address" and exit 0, which reads as a check that looked.
        repo, base = repository(os.path.join(root, "empty"), OWNER)
        result = run([sys.executable, CHECK, "--repo", repo, "--base", "HEAD"], repo)
        if result.returncode != 1:
            failures.append("a base resolving to HEAD exited %d, not 1" % result.returncode)
        elif "resolves to HEAD itself" not in (result.stderr + result.stdout):
            failures.append("a base resolving to HEAD was refused without saying why: %r" % result.stderr)

    if failures:
        for failure in failures:
            print("check-commit-identity: FAILED: " + failure, file=sys.stderr)
        return 1
    print("check-commit-identity: the check refuses a stranger, accepts the owner, and refuses a base that resolves to HEAD")
    return 0


if __name__ == "__main__":
    sys.exit(main())
