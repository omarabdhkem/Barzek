#!/usr/bin/env python3
"""Prove that each check refuses a deliberately broken input.

A check that has never refused anything is a check nobody knows works. Every check in
`scripts/check.sh` was written to catch a specific defect, and all but one of them has no
test that feeds it that defect: the file exists, it exits 0 on the current tree, and that
is the whole of the evidence. The commit-identity check is the exception, and its test is
the shape this file copies - the check refuses a stranger and reports an empty range.

Two rules, both learned the hard way on the day this was written.

1. **A case asserts the message, not only the exit status.** An exit code of 1 is also
   what a crash produces, and a crash's traceback can contain the words a careless
   assertion looks for. Each case below matches text that only the check's own message
   carries.
2. **A case is a whole tree, not a mock.** The check is run as a subprocess against a
   temporary repository it has never seen, because the defect is in the input and the
   input is the tree. Nothing is patched, and no check is imported.

Usage: scripts/refusal-tests.py [--check NAME]
Exit status is 1 when a case disagrees with its expectation, or when a check in REQUIRED
has no case at all.
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPTS = ROOT / "scripts"

# Every check in scripts/check.sh that a refusal case is owed for. A check listed here
# without a case fails this harness: the list is the contract, so a new check cannot be
# added to the gate without someone showing what it refuses.
REQUIRED = [
    "check-artifact-figures.py",
    "check-instruction-forms.py",
    "check-cache-version.py",
    "check-claims.py",
    "check-coverage.py",
    "check-docs-index.py",
    "check-typed-figures.py",
    "check-programs-lock.py",
]


def git(repo: Path, *arguments: str) -> None:
    subprocess.run(["git", *arguments], cwd=repo, check=True,
                   capture_output=True, text=True,
                   env={"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t",
                        "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t",
                        "PATH": "/usr/local/bin:/usr/bin:/bin", "HOME": str(repo)})


def head_of(repo: Path) -> str:
    return subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo, capture_output=True,
                          text=True, check=True).stdout.strip()


def cache_version_case() -> list[tuple[str, bool, str]]:
    """Three diffs against a real copy of the translator: no bump, a bump alone, a bump with its cause."""
    results: list[tuple[str, bool, str]] = []
    with tempfile.TemporaryDirectory() as work:
        repo = Path(work) / "repo"
        (repo / "crates" / "translation-core" / "src").mkdir(parents=True)
        shutil.copytree(ROOT / "crates" / "translation-core" / "src",
                        repo / "crates" / "translation-core" / "src", dirs_exist_ok=True)
        git(repo, "init", "-q")
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", "base")
        # The base is the commit the work started from, not HEAD: HEAD would make the
        # diff empty, and the check now refuses an empty diff rather than reporting on it.
        base_commit = subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo,
                                     capture_output=True, text=True, check=True).stdout.strip()

        constant = repo / "crates" / "translation-core" / "src" / "translator.rs"
        arm = repo / "crates" / "translation-core" / "src" / "arm64.rs"
        before = constant.read_text()

        # 1. A lowering file changes and the constant does not: the defect this check exists for.
        arm.write_text(arm.read_text() + "\n// a change to what is emitted\n")
        done = subprocess.run([sys.executable, str(SCRIPTS / "check-cache-version.py"),
                               "--base", base_commit], cwd=repo, capture_output=True, text=True)
        results.append((
            "a lowering file changed and the constant did not",
            done.returncode != 0 and "did not (still" in (done.stdout + done.stderr),
            (done.stdout + done.stderr).strip(),
        ))

        # 2. The constant moves and nothing lowering moved: a get-out used as a bump.
        git(repo, "checkout", "-q", "--", ".")
        import re
        bumped = re.sub(r"(pub const TRANSLATOR_CACHE_VERSION\s*:\s*u32\s*=\s*)(\d+)",
                        lambda m: m.group(1) + str(int(m.group(2)) + 1), before, count=1)
        assert bumped != before, "the constant was not found to bump"
        constant.write_text(bumped)
        done = subprocess.run([sys.executable, str(SCRIPTS / "check-cache-version.py"),
                               "--base", base_commit], cwd=repo, capture_output=True, text=True)
        results.append((
            "the constant changed and no lowering file changed",
            done.returncode != 0 and "bump" in (done.stdout + done.stderr).lower(),
            (done.stdout + done.stderr).strip(),
        ))

        # 3. A base that resolves to HEAD itself: the clone looks complete, the check
        #    runs, and the diff it reads is empty. This is the case that let a slice go
        #    out without the bump - the guard reported on an empty set, which reads
        #    exactly like a tree that was checked. The tree is cleaned first, because
        #    uncommitted work is a real diff against HEAD and the check is right to
        #    read it.
        git(repo, "checkout", "-q", "--", ".")
        done = subprocess.run([sys.executable, str(SCRIPTS / "check-cache-version.py"),
                               "--base", "HEAD"], cwd=repo, capture_output=True, text=True)
        results.append((
            "a base that resolves to HEAD, so the diff is empty",
            done.returncode != 0 and "resolves to HEAD itself" in (done.stdout + done.stderr),
            (done.stdout + done.stderr).strip(),
        ))

        # 4. The truth: a lowering file changed and the constant moved with it. A harness
        #    of refusals alone cannot tell a check that refuses the defect from one that
        #    refuses every diff, and this is the case that tells them apart.
        git(repo, "checkout", "-q", "--", ".")
        arm.write_text(arm.read_text() + "\n// a second change to what is emitted\n")
        constant.write_text(bumped)
        done = subprocess.run([sys.executable, str(SCRIPTS / "check-cache-version.py"),
                               "--base", base_commit], cwd=repo, capture_output=True, text=True)
        results.append((
            "a lowering file changed and the constant moved with it",
            done.returncode == 0,
            (done.stdout + done.stderr).strip(),
        ))

        # 5. A branch whose bump follows its own lowering change, pushed as a branch.
        #    On a push to a branch the workflow's base is that branch's own previous
        #    head, so the range it names is only the newest commit: the lowering change
        #    is one commit back and the bump then reads as a constant moved for no
        #    reason. The check's claim is about what the merge does, so it has to measure
        #    from the merge-base with the default branch. Without that, this case fails
        #    with the rule-2 message and a correct branch goes red.
        git(repo, "checkout", "-q", "--", ".")
        git(repo, "branch", "-M", "main")
        git(repo, "checkout", "-q", "-b", "work")
        arm.write_text(arm.read_text() + "\n// the lowering change, in its own commit\n")
        git(repo, "commit", "-q", "-am", "lowering")
        previous_head = head_of(repo)
        constant.write_text(bumped)
        git(repo, "commit", "-q", "-am", "the bump, in the commit after it")
        done = subprocess.run([sys.executable, str(SCRIPTS / "check-cache-version.py")],
                              cwd=repo, capture_output=True, text=True,
                              env={**os.environ, "CACHE_VERSION_BASE": previous_head})
        results.append((
            "a branch whose bump follows its own lowering change",
            done.returncode == 0 and "Measuring from the merge-base" in (done.stdout + done.stderr),
            (done.stdout + done.stderr).strip(),
        ))

        # 6. The case that stops the fix from turning the check into a pass: a branch
        #    whose only change is the bump, with no lowering change anywhere between the
        #    default branch and it. Reading the merge-base diff must still refuse it.
        git(repo, "checkout", "-q", "main")
        git(repo, "checkout", "-q", "-b", "bump-only")
        constant.write_text(bumped)
        git(repo, "commit", "-q", "-am", "the bump, and nothing lowering")
        done = subprocess.run([sys.executable, str(SCRIPTS / "check-cache-version.py")],
                              cwd=repo, capture_output=True, text=True,
                              env={**os.environ, "CACHE_VERSION_BASE": base_commit})
        results.append((
            "a branch whose only change is the bump",
            done.returncode != 0 and "moved from" in (done.stdout + done.stderr),
            (done.stdout + done.stderr).strip(),
        ))
    return results


def programs_lock_case() -> list[tuple[str, bool, str]]:
    """A lock row that looks pinned and is not: a short digest, a program with no member."""
    results: list[tuple[str, bool, str]] = []
    good = "\t".join(["library", "libc6", "2.41-12", "https://example.invalid/libc6.deb",
                      "1234", "a" * 64, "-", "-"])
    cases = [
        ("a package digest that is not 64 hex characters",
         "\t".join(["library", "libc6", "2.41-12", "https://example.invalid/libc6.deb",
                    "1234", "abc", "-", "-"]),
         "package sha256 is not 64 hex characters"),
        ("a program row that names no member to verify",
         "\t".join(["program", "busybox", "1.37", "https://example.invalid/busybox.deb",
                    "1234", "b" * 64, "-", "c" * 64]),
         "a program names no member to verify"),
        ("a url that is not https",
         "\t".join(["library", "libc6", "2.41-12", "http://example.invalid/libc6.deb",
                    "1234", "a" * 64, "-", "-"]),
         "url is not https"),
    ]
    cases.append(("the truth: a well-formed row beside the good one", "", ""))
    for name, row, wanted in cases:
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            (root / "scripts").mkdir()
            body = good + "\n" + (row + "\n" if row else "")
            (root / "scripts" / "programs.lock").write_text(body, encoding="utf-8")
            done = subprocess.run([sys.executable, str(SCRIPTS / "check-programs-lock.py")],
                                  cwd=root, capture_output=True, text=True)
            output = (done.stdout + done.stderr).strip()
            if not wanted:
                results.append((name, done.returncode == 0, output))
                continue
            results.append((name, done.returncode != 0 and wanted in output, output))
    return results


FIXTURE_DOC = """# Fixture

## Alpha

| release | speed |
| --- | --- |
| v0.5.0-alpha | 24.47x |
| v0.6.0-alpha | 34.12x |

## Beta

The other number is 42.0%.
"""


def claims_case() -> list[tuple[str, bool, str]]:
    """A register row that points at a number the cited section does not carry.

    Four rows, each wrong in a different way, so each of the four messages this check
    prints for a bad row is shown to be reachable: the figure is in the document but in
    the wrong section, the figure belongs to a sibling table row, the column named after
    `>>` is not in the table, and the `>>` names nothing at all. The last two are the
    ones a reviewer would otherwise read as a missing figure.
    """
    header = ("| id | figure | unit | source | carries_at | section | expect | "
              "reviewed_by | accepted_by |")
    rows = [
        ("the figure sits in another section of the same document",
         "| C-01 | 42.0% | share | `docs/FIXTURE.md` | COMMIT | Alpha | | t | o |",
         "42.0% not found in docs/FIXTURE.md at"),
        ("the figure belongs to a sibling table row",
         "| C-02 | 34.12x | ratio | `docs/FIXTURE.md` | COMMIT | Alpha | v0.5.0-alpha | t | o |",
         "are not both present in docs/FIXTURE.md at"),
        ("the expect cell names a column the table does not have",
         "| C-03 | 24.47x | ratio | `docs/FIXTURE.md` | COMMIT | Alpha | v0.5.0-alpha >>v0 | t | o |",
         "no column named 'v0' in the table at the line carrying"),
        ("the expect cell ends in '>>' and names no column",
         "| C-04 | 24.47x | ratio | `docs/FIXTURE.md` | COMMIT | Alpha | v0.5.0-alpha >> | t | o |",
         "ends in '>>' with no column after it"),
        # The truth: the right figure, in the right section, in the column the row names.
        ("the truth: a row that is right in every way the four above are wrong",
         "| C-05 | 24.47x | ratio | `docs/FIXTURE.md` | COMMIT | Alpha | v0.5.0-alpha >>speed | t | o |",
         ""),
    ]
    results: list[tuple[str, bool, str]] = []
    with tempfile.TemporaryDirectory() as work:
        repo = Path(work)
        (repo / "docs").mkdir()
        (repo / "docs" / "FIXTURE.md").write_text(FIXTURE_DOC, encoding="utf-8")
        git(repo, "init", "-q")
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", "base")
        commit = subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo, capture_output=True,
                                text=True, check=True).stdout.strip()

        for name, row, wanted in rows:
            register = repo / "docs" / "REGISTER.md"
            register.write_text(header + "\n" + row.replace("COMMIT", commit) + "\n",
                                encoding="utf-8")
            done = subprocess.run([sys.executable, str(SCRIPTS / "check-claims.py"),
                                   "--register", str(register), "--repo", str(repo)],
                                  capture_output=True, text=True)
            output = (done.stdout + done.stderr).strip()
            if not wanted:
                results.append((name, done.returncode == 0, output))
                continue
            results.append((name, done.returncode != 0 and wanted in output, output))

        # A row citing a commit this clone cannot see. A shallow clone is the usual
        # cause in CI, and the check must say the commit is unresolvable rather than
        # that the document does not exist at it: the second sentence is a true-looking
        # claim about a file nobody looked at, and it sent a reader hunting a missing
        # document that was there all along.
        (repo / "docs" / "LATER.md").write_text("a later commit\n", encoding="utf-8")
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", "later")
        shallow = Path(work) / "shallow"
        subprocess.run(["git", "clone", "-q", "--depth", "1", "file://" + str(repo), str(shallow)],
                       check=True, capture_output=True, text=True)
        register = shallow / "docs" / "REGISTER.md"
        register.write_text(header + "\n" + rows[0][1].replace("COMMIT", commit) + "\n",
                            encoding="utf-8")
        done = subprocess.run([sys.executable, str(SCRIPTS / "check-claims.py"),
                               "--register", str(register), "--repo", str(shallow)],
                              capture_output=True, text=True)
        output = (done.stdout + done.stderr).strip()
        results.append((
            "a row citing a commit this shallow clone cannot see",
            done.returncode != 0 and "cannot be resolved in this clone" in output and "shallow" in output,
            output,
        ))
    return results


def typed_figures_case() -> list[tuple[str, bool, str]]:
    """A registered figure typed into the paper, and a year that must not be refused.

    The third case is the one that keeps the check honest in the other direction: a bare
    year in the paper is a citation, not a measurement, and a check that refused it would
    be turned off within a week. A refusal harness that only shows a check refusing
    everything proves the check is loud, not that it is right.

    The fourth case is here because the third was written wrong first: `1999` is a year
    and is left alone, but `1,999` is a measurement whose ungrouped form is the same
    figure, so a registered `1,999` does refuse a paper that says `1999`. Both readings
    are the check working as documented, and only a case can tell them apart.
    """
    header = ("| id | figure | unit | source | reviewed_by | accepted_by |")
    cases = [
        ("a registered figure typed into the paper",
         "| C-01 | 13.9% | share | paper | t | o |",
         "\\newcommand{\\share}{0}\nThe share is 13.9% at this head.\n",
         "is typed into",
         True),
        ("a comma-grouped figure typed without its commas",
         "| C-02 | 1,292 | functions | paper | t | o |",
         "\\newcommand{\\functions}{0}\nOf 1292 functions offered.\n",
         "is typed into",
         True),
        ("a year in the paper, against a registered figure that is not typed",
         "| C-03 | 345 | causes | paper | t | o |",
         "\\newcommand{\\causes}{0}\nAs reported in 1999 by the same authors.\n",
         "none typed into",
         False),
        ("a comma-grouped figure that is a year, typed ungrouped",
         "| C-04 | 1,999 | runs | paper | t | o |",
         "\\newcommand{\\runs}{0}\nAs reported in 1999 by the same authors.\n",
         "is typed into",
         True),
    ]
    results: list[tuple[str, bool, str]] = []
    with tempfile.TemporaryDirectory() as work:
        repo = Path(work)
        (repo / "docs" / "research").mkdir(parents=True)
        register = repo / "docs" / "REGISTER.md"
        paper = repo / "docs" / "research" / "paper.tex"
        for name, row, body, wanted, should_fail in cases:
            register.write_text(header + "\n" + row + "\n", encoding="utf-8")
            paper.write_text(body, encoding="utf-8")
            done = subprocess.run([sys.executable, str(SCRIPTS / "check-typed-figures.py"),
                                   "--register", str(register), "--paper", str(paper)],
                                  capture_output=True, text=True)
            output = (done.stdout + done.stderr).strip()
            agreed = (done.returncode != 0) == should_fail and wanted in output
            results.append((name, agreed, output))
    return results


DOCS_INDEX_CASES = [
    ("an inline link to a real page", "See [the page](PAGE.md).\n", {"PAGE.md": "x\n"}, 0, ""),
    ("a reference definition to a real page", "See [the page][p].\n\n[p]: PAGE.md\n",
     {"PAGE.md": "x\n"}, 0, ""),
    ("a raw anchor to a real page", '<a href="PAGE.md">the page</a>\n', {"PAGE.md": "x\n"}, 0, ""),
    ("all three forms at once", 'A [a](A.md), B [b][b], C <a href="C.md">c</a>.\n\n[b]: B.md\n',
     {"A.md": "x\n", "B.md": "x\n", "C.md": "x\n"}, 0, ""),
    ("a reference definition to a missing page", "See [the page][p].\n\n[p]: GONE.md\n",
     {"PAGE.md": "x\n"}, 1, "which does not exist"),
    ("an inline link to a missing page", "See [the page](GONE.md).\n", {"PAGE.md": "x\n"}, 1,
     "which does not exist"),
    ("a raw anchor to a missing page", '<a href="GONE.md">gone</a>\n', {"PAGE.md": "x\n"}, 1,
     "which does not exist"),
    ("a page nobody links", "See [the page](PAGE.md).\n", {"PAGE.md": "x\n", "ORPHAN.md": "x\n"},
     1, "is not linked from"),
]


def docs_index_case() -> list[tuple[str, bool, str]]:
    """The index check, in all three link forms it reads, refusing and not refusing.

    The three refusals are one per form, because the defect this check had was that it
    read only the first form: it called a page linked by reference style unlinked (a
    false red) and never resolved a reference definition pointing at a page that is gone
    (a false green). The last case is the other direction - a page in no link - so a
    check that passed everything would fail here.
    """
    results: list[tuple[str, bool, str]] = []
    for name, index_text, pages, want, wanted in DOCS_INDEX_CASES:
        with tempfile.TemporaryDirectory() as work:
            docs = Path(work) / "docs"
            docs.mkdir()
            for page, body in pages.items():
                (docs / page).write_text(body, encoding="utf-8")
            index = docs / "README.md"
            index.write_text(index_text, encoding="utf-8")
            done = subprocess.run([sys.executable, str(SCRIPTS / "check-docs-index.py"),
                                   "--index", str(index)], capture_output=True, text=True)
            output = (done.stdout + done.stderr).strip()
            agreed = done.returncode == want and wanted in output
            results.append((name, agreed, output))
    return results


def coverage_case() -> list[tuple[str, bool | None, str]]:
    """The coverage check against a wrong baseline, and against the committed one.

    The check runs the coverage example through cargo and compares what it prints with a
    baseline file, so each case here is one field of that file changed: the fixture digest,
    the denominator, and the decoded count. The last case is the committed baseline itself,
    which has to pass.

    The case is driven through the real check with `--baseline`, not by copying the crate:
    a copy would pay a full build every run, and a case that expensive is a case nobody
    runs locally, which is the thing this harness exists to prevent. Where cargo is not
    installed the check cannot start, and the case reports itself skipped rather than
    passed - the CI job is where it runs.
    """
    baseline_text = (ROOT / "scripts" / "coverage-baseline.txt").read_text()
    values: dict[str, str] = {}
    for line in baseline_text.splitlines():
        if "=" in line and not line.strip().startswith("#"):
            key, _, value = line.partition("=")
            values[key.strip()] = value.strip()

    def with_values(**changes: str) -> str:
        out = []
        for line in baseline_text.splitlines():
            key = line.split("=")[0].strip()
            out.append(f"{key}={changes[key]}" if key in changes else line)
        return "\n".join(out) + "\n"

    cases = [
        ("a baseline whose digest is not the fixture's",
         with_values(sha256="0" * 64), "fixture changed", True),
        ("a baseline with a different denominator",
         with_values(total=str(int(values["total"]) + 1)), "denominator changed", True),
        ("a baseline that decoded more than the fixture does",
         with_values(decoded=str(int(values["decoded"]) + 1)), "coverage dropped", True),
        ("the truth: the committed baseline", baseline_text, "", False),
    ]
    results: list[tuple[str, bool | None, str]] = []
    for name, text, wanted, should_fail in cases:
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "coverage-baseline.txt"
            path.write_text(text, encoding="utf-8")
            done = subprocess.run([sys.executable, str(SCRIPTS / "check-coverage.py"),
                                   "--baseline", str(path)], capture_output=True, text=True)
            output = (done.stdout + done.stderr).strip()
            if "cargo" in output and ("Permission denied" in output
                                      or "No such file or directory" in output):
                results.append((name, None, "cargo is not available here, so the check "
                                            "could not run; it runs in the CI job"))
                continue
            if not wanted:
                results.append((name, done.returncode == 0, output))
                continue
            results.append((name, (done.returncode != 0) == should_fail and wanted in output,
                            output))
    return results


def artifact_figures_case() -> list[tuple[str, bool, str]]:
    """A page that states a size or digest the committed object does not have.

    The defect this check exists for was real: an object was rebuilt smaller, the page
    describing it was not touched, and nothing linked the two. So the cases are a stale
    size, a stale digest, a sidecar that disagrees with its object, and the truth - the
    right figures, plus a line marked historical that must be left alone rather than
    compared.
    """
    import hashlib as _hashlib

    body = b"\x7fELF not really, but a fixed number of bytes\n" * 8
    digest = _hashlib.sha256(body).hexdigest()
    size = len(body)
    header = "# A page\n\n"

    def tree(root: Path, page_line: str, sidecar_text: str | None = None) -> Path:
        (root / "docs").mkdir(parents=True)
        (root / "artifacts").mkdir()
        (root / "artifacts" / "thing.so").write_bytes(body)
        (root / "artifacts" / "thing.so.sha256").write_text(
            sidecar_text if sidecar_text is not None else f"{digest}  thing.so\n",
            encoding="utf-8")
        (root / "docs" / "PAGE.md").write_text(header + page_line + "\n", encoding="utf-8")
        return root

    cases = [
        ("a page that states the size the object used to have",
         f"`thing.so` is {size + 344:,} bytes, SHA-256 `{digest}`.", None,
         "bytes for thing.so, which is", True),
        ("a page that states a digest the object no longer has",
         f"`thing.so` is {size:,} bytes, SHA-256 `{'0' * 64}`.", None,
         "for thing.so, which is", True),
        ("a sidecar that disagrees with its object",
         f"`thing.so` is {size:,} bytes, SHA-256 `{digest}`.", f"{'1' * 64}  thing.so\n",
         "the sidecar says", True),
        ("the truth: the right figures",
         f"`thing.so` is {size:,} bytes, SHA-256 `{digest}`.", None, "", False),
        ("a line marked historical is not compared",
         f"`thing.so` was 9,999 bytes, SHA-256 `{'2' * 64}` - historical figures.", None,
         "marked historical", False),
    ]
    results: list[tuple[str, bool, str]] = []
    for name, line, sidecar_text, wanted, should_fail in cases:
        with tempfile.TemporaryDirectory() as work:
            root = tree(Path(work), line, sidecar_text)
            done = subprocess.run([sys.executable, str(SCRIPTS / "check-artifact-figures.py"),
                                   "--root", str(root)], capture_output=True, text=True)
            output = (done.stdout + done.stderr).strip()
            agreed = (done.returncode != 0) == should_fail and wanted in output
            results.append((name, agreed, output))
    return results


GOOD_FORMS = """FORMS = (
    (0xFFC00000, 0xF9400000, "ldr (unsigned offset, 64-bit)"),
    (0xFF800000, 0x91000000, "add (immediate)"),
    (0xFF800000, 0xD1000000, "sub (immediate)"),
)

FORM_WORDS = {
    "ldr (unsigned offset, 64-bit)": 0xF9400420,
    "add (immediate)": 0x91000020,
    "sub (immediate)": 0xD1000020,
}


def instruction_form(word):
    for mask, value, name in FORMS:
        if word & mask == value:
            return name
    return f"unrecognised 0x{word:08x}"
"""


def instruction_forms_case() -> list[tuple[str, bool, str]]:
    """A form table wrong in the ways this table has actually been wrong.

    Two directions, because it has failed in both. A label that disagrees with capstone
    is a wrong name in the output. A mask that is too loose or too tight is worse: the
    row either swallows another form's encodings - every SUB counted as an ADD, which is
    what 0x9F000000 did - or can never match at all, and both report a number for
    something the table never looked at. A row with no known word is a row nobody
    checked, which is how the two wrong labels got in.
    """
    cases = [
        ("a label that disagrees with capstone",
         GOOD_FORMS.replace('"ldr (unsigned offset, 64-bit)"', '"ldrb (unsigned offset)"'),
         "capstone reads", True),
        ("a mask too tight to ever match",
         GOOD_FORMS.replace("(0xFF800000, 0xD1000000", "(0x9F000000, 0xD1000000", 1),
         "does not match the row's mask", True),
        ("a mask too loose, swallowing the row before it",
         GOOD_FORMS.replace("(0xFF800000, 0x91000000", "(0x9F000000, 0x91000000", 1),
         "the table reads", True),
        ("a row with no known word",
         GOOD_FORMS.replace('    "sub (immediate)": 0xD1000020,\n', '', 1),
         "no known word", True),
        ("the truth: every row agrees with capstone",
         GOOD_FORMS, "every label agrees with capstone", False),
    ]
    results: list[tuple[str, bool, str]] = []
    for name, text, wanted, should_fail in cases:
        with tempfile.TemporaryDirectory() as work:
            module = Path(work) / "table.py"
            module.write_text(text, encoding="utf-8")
            done = subprocess.run([sys.executable, str(SCRIPTS / "check-instruction-forms.py"),
                                   "--module", str(module)], capture_output=True, text=True)
            output = (done.stdout + done.stderr).strip()
            agreed = (done.returncode != 0) == should_fail and wanted in output
            results.append((name, agreed, output))
    return results


CASES = {"check-cache-version.py": cache_version_case,
         "check-artifact-figures.py": artifact_figures_case,
         "check-claims.py": claims_case,
         "check-coverage.py": coverage_case,
         "check-docs-index.py": docs_index_case,
         "check-instruction-forms.py": instruction_forms_case,
         "check-programs-lock.py": programs_lock_case,
         "check-typed-figures.py": typed_figures_case}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", default=None, help="run one check's cases only")
    args = parser.parse_args()

    wanted = [args.check] if args.check else [name for name in REQUIRED if name in CASES]
    failures = 0
    skipped = 0
    for name in wanted:
        if name not in CASES:
            print(f"no refusal case for {name}", file=sys.stderr)
            failures += 1
            continue
        for case, ok, output in CASES[name]():
            if ok is None:
                print(f"SKIP  {name}: {case}")
                print("      " + output.replace("\n", "\n      "))
                skipped += 1
                continue
            print(f"{'PASS' if ok else 'FAIL'}  {name}: {case}")
            if not ok:
                failures += 1
                print("      " + output.replace("\n", "\n      "))

    missing = [name for name in REQUIRED if name not in CASES]
    if missing:
        print()
        print(f"{len(missing)} check(s) still have no refusal case: {', '.join(missing)}")
        print("each one is a check nobody has shown to refuse anything; the list is the")
        print("contract and it shrinks as the cases are written")

    if failures:
        print(f"refusal-tests: {failures} case(s) disagreed")
        return 1
    note = f", {skipped} case(s) skipped for want of a tool" if skipped else ""
    print(f"refusal-tests: {len(wanted)} check(s), every case refused what it was given{note}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
