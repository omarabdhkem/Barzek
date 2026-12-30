#!/usr/bin/env python3
"""Rule 6: a change to what the cache key describes bumps TRANSLATOR_CACHE_VERSION.

The persistent code cache is keyed by the ELF digest, the backend identity and
`TRANSLATOR_CACHE_VERSION`. The first two describe the input; the constant is the
only thing that describes the *output* - the emitted x86_64 and the set of
instructions that produce it. Nothing else in the build knows about it, so a
forgotten bump passes every other check: the tree is correct, the tests pass, and
a block cached under the old lowering keeps answering with the old result. The
symptom is "I fixed it and the number did not move", which reads as a bug in the
fix rather than as a stale cache entry.

So the constant is checked against the diff, in both directions:

1. A file that participates in lowering changed, and the constant did not: fail.
   That is the bug this exists for.
2. The constant changed, and no lowering file changed: fail. Not because it is
   dangerous, but because a constant used as a get-out makes the next real bump
   invisible against the noise.

The classification is closed. Every `.rs` file under `crates/translation-core/src`
is listed below as lowering or as not lowering, each with its reason, and a file
that is in neither list fails the check. A new module under the translator that
nobody classified is exactly the hole this rule would otherwise have: it would
change emitted code and the diff would look like every other diff.

Usage: scripts/check-cache-version.py [--base REF]
"""

import argparse
import os
import re
import subprocess
import sys

CONSTANT = "TRANSLATOR_CACHE_VERSION"
CONSTANT_FILE = "crates/translation-core/src/translator.rs"
WATCHED = "crates/translation-core/src"
PATTERN = re.compile(
    r"pub const " + CONSTANT + r"\s*:\s*u32\s*=\s*(\d+)\s*;"
)

# Files whose contents the cache key has to describe: a change here can change
# the bytes emitted for the same input, so an entry cached before it is wrong
# after it.
LOWERING = {
    "crates/translation-core/src/translator.rs": "the emitter itself",
    "crates/translation-core/src/arm64.rs": "decodes and classifies the guest instruction, which decides what is emitted",
    "crates/translation-core/src/x86_64.rs": "the host encoder: it produces the bytes",
    "crates/translation-core/src/code_map.rs": "decides the body a unit is emitted for, and the key names the entry rather than the bytes",
    "crates/translation-core/src/guest/code_map.rs": "builds the map the translator is handed, so it decides the bodies too",

}

# Everything else under the watched directory, with the reason it cannot change
# emitted code for the same input.
NOT_LOWERING = {
    "crates/translation-core/src/lib.rs": "module list and re-exports",
    "crates/translation-core/src/backend.rs": "backend dispatch and the trait; the cache key carries backend identity separately, and the implementations are translator.rs and interpreter.rs",
    "crates/translation-core/src/interpreter.rs": "the reference executor; a plan it produces is keyed by its own backend identity",
    "crates/translation-core/src/code_cache.rs": "the cache: it reads the key, it is not part of it",
    "crates/translation-core/src/error.rs": "typed refusals; a refusal is never a cached translation",
    "crates/translation-core/src/exec_mem.rs": "W^X allocation, not emission",
    "crates/translation-core/src/memory.rs": "guest memory the emitted code reaches through the runtime",
    "crates/translation-core/src/runtime.rs": "the dispatcher the emitted block returns to; it carries an address, not a shape",
    "crates/translation-core/src/simd_bridge.rs": "host copy and CRC primitives the bridge calls, not instructions the emitter produces",
    "crates/translation-core/src/guest/address_space.rs": "maps an image; it does not decide what is emitted for it",
    "crates/translation-core/src/guest/elf.rs": "reads the image; it does not decide what is emitted for it",
    "crates/translation-core/src/guest/images.rs": "the images the tests load",
    "crates/translation-core/src/guest/fixtures.rs": "test fixtures",
    "crates/translation-core/src/discovery.rs": "nothing calls it yet: it is a module and its tests, and the runtime wiring lands in its own PR, which moves this entry to LOWERING in the same commit - the check describes what is true today, and the wiring is where the truth changes",
    "crates/translation-core/src/guest/mod.rs": "module list for the loader",
}


def git(*arguments):
    result = subprocess.run(
        ["git", *arguments], capture_output=True, text=True, check=False
    )
    if result.returncode != 0:
        sys.exit(
            "cache version check: `git "
            + " ".join(arguments)
            + "` failed, so the diff this check reads does not exist:\n"
            + result.stderr.strip()
        )
    return result.stdout


def resolve_base(explicit):
    if explicit:
        return explicit
    for candidate in ("origin/main", "main"):
        if subprocess.run(
            ["git", "rev-parse", "--verify", "--quiet", candidate],
            capture_output=True,
            text=True,
            check=False,
        ).returncode == 0:
            return candidate
    sys.exit(
        "cache version check: no base branch to compare against (tried origin/main, main). "
        "Pass --base REF. This check reads a diff; without one it cannot pass, and a guard "
        "that cannot fail is not a guard."
    )


def version_at(revision):
    if revision == "WORKTREE":
        text = open(CONSTANT_FILE, encoding="utf-8").read()
    else:
        text = git("show", revision + ":" + CONSTANT_FILE)
    match = PATTERN.search(text)
    if not match:
        sys.exit(
            "cache version check: " + CONSTANT + " is not declared in " + CONSTANT_FILE
            + " at " + revision + ". Either it moved (then update CONSTANT_FILE here) or it "
            "was removed (then this check is measuring nothing)."
        )
    return int(match.group(1))


def without_constant(text):
    """The file with the version line blanked out.

    THE TRAP, because the next person to touch this will reintroduce it: the
    constant lives in the emitter, so a bump is itself a change to a lowering
    file. Compare the file as it stands and every bump looks like a lowering
    change, rule 2 can never fire, and the check quietly becomes "a lowering
    change needs a bump" - which is the half of the rule that was already
    followed. Blanking the version line before comparing is what lets the two
    rules be about different things: the code around the constant, and the
    constant. Do not remove this comparison because a test looked redundant.
    """
    return PATTERN.sub("pub const " + CONSTANT + ": u32 = <blanked>;", text)


def really_changed(path, base_revision):
    """Whether a lowering file changed in anything but the constant."""
    if path != CONSTANT_FILE:
        return True
    before = without_constant(git("show", base_revision + ":" + path))
    after = without_constant(open(path, encoding="utf-8").read())
    return before != after


def changed_paths(base_revision):
    """Paths that differ between the merge base and the working tree."""
    output = git("diff", "--name-status", "-M", base_revision)
    paths = []
    for line in output.splitlines():
        if not line.strip():
            continue
        fields = line.split("\t")
        status = fields[0]
        # A rename reports the destination last; both sides count, because the
        # old path disappearing is also a change to what is emitted.
        paths.extend(fields[1:])
    # A module is usually added before it is staged, so the untracked set counts
    # too: a new file that is not yet committed is still a file that would reach
    # the build, and the classification is what this check is for.
    untracked = git("ls-files", "--others", "--exclude-standard")
    paths.extend(line for line in untracked.splitlines() if line.strip())
    return paths


def main():
    parser = argparse.ArgumentParser(add_help=True)
    parser.add_argument("--base", default=None)
    arguments = parser.parse_args()

    base = resolve_base(arguments.base)
    merge_base = git("merge-base", base, "HEAD").strip()
    if not merge_base:
        sys.exit("cache version check: " + base + " and HEAD have no merge base")

    changed = changed_paths(merge_base)
    watched = [path for path in changed if path.startswith(WATCHED + "/")]

    unclassified = sorted(
        path
        for path in watched
        if path not in LOWERING and path not in NOT_LOWERING
    )

    # A new directory under the watched tree is a hole even when the file inside
    # it happens to be classified: the classification is per file, so an
    # unfamiliar directory means somebody is grouping lowering code somewhere this
    # check does not know to look.
    known_directories = {
        os.path.dirname(path) for path in list(LOWERING) + list(NOT_LOWERING)
    }
    unknown_directories = sorted(
        {
            os.path.dirname(path)
            for path in watched
            if os.path.dirname(path) not in known_directories
        }
    )

    lowering_changed = sorted(
        path for path in watched if path in LOWERING and really_changed(path, merge_base)
    )
    before = version_at(merge_base)
    after = version_at("WORKTREE")

    failures = []
    if unclassified:
        failures.append(
            "these files are under "
            + WATCHED
            + " and are classified as neither lowering nor not lowering, so nothing here "
            "knows whether a change to them changes emitted code:\n"
            + "\n".join("  " + path for path in unclassified)
            + "\n  Add each to LOWERING or to NOT_LOWERING in scripts/check-cache-version.py, "
            "with the reason. The list fails closed on purpose: an unclassified module is the "
            "hole this rule would otherwise have."
        )
    if unknown_directories:
        failures.append(
            "these directories are new under "
            + WATCHED
            + " and this check does not know them:\n"
            + "\n".join("  " + path for path in unknown_directories)
            + "\n  Classify the files in them, in scripts/check-cache-version.py."
        )
    if lowering_changed and after == before:
        failures.append(
            "lowering changed and "
            + CONSTANT
            + " did not (still "
            + str(after)
            + "):\n"
            + "\n".join("  " + path for path in lowering_changed)
            + "\n  A block cached under the old lowering keeps answering with the old result. "
            "Bump " + CONSTANT + " in " + CONSTANT_FILE + "."
        )
    if not lowering_changed and after != before:
        failures.append(
            CONSTANT
            + " moved from "
            + str(before)
            + " to "
            + str(after)
            + " and no lowering file changed.\n"
            "  A constant used as a get-out makes the next real bump invisible against the "
            "noise. Either revert the bump, or this change does lower something and belongs "
            "in the lowering list."
        )

    if failures:
        print("\n\n".join(failures), file=sys.stderr)
        sys.exit(1)

    print(
        "cache version: "
        + str(after)
        + " ("
        + str(len(lowering_changed))
        + " lowering file(s) changed, "
        + str(len(watched))
        + " watched)"
    )


if __name__ == "__main__":
    main()
