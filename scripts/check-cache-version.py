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

The diff this reads is the merge's diff, and that is not the same thing as the
last push's diff. `github.event.before` on a push to a branch is that branch's
own previous head, so the range it names is only the newest commit; on a branch
whose lowering change landed in the commit before the bump, the bump then reads
as "the constant moved and nothing lowering changed" and rule 2 fires on the
one commit that could not have carried its own cause. That is how a correct
branch went red. The claim here is about what the merge does, so on a branch
the base is the merge-base with the default branch, and the previous tip is
kept only on a push to the default branch itself, where it is the same thing.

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
    "crates/translation-core/src/state.rs": "the guest context the emitted code writes at fixed offsets: a field added or moved is a change to the bytes the block produces",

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


# --- reachability -----------------------------------------------------------
#
# The classification above is a claim about intent, and a claim about intent is
# exactly what fails silently: if the runtime wiring starts calling discovery.rs
# and nobody moves its entry to LOWERING, the file changes emitted code, the
# entry still says not-lowering, and the bump is missed with nothing failing.
#
# So the classification is also checked against the code. The invariant: a file
# classified not-lowering must not be reachable from any lowering file. The
# moment a lowering file imports it, this goes red and the only way back to green
# is to move the entry - at which point the two-direction rules above require the
# bump.
#
# The graph follows `mod` and `use crate::...` inside crates/translation-core/src
# rather than crate boundaries, because a lowering file reaching a not-lowering
# one through another module is the same hole one level down. Test modules are
# excluded: `#[cfg(test)] mod tests` and `#[cfg(test)] mod x;` are removed before
# the scan, so legitimate test wiring does not trip it.


def strip_test_modules(text):
    """The file with `#[cfg(test)] mod ... { ... }` blocks and declarations removed."""
    out = []
    index = 0
    while True:
        marker = text.find("#[cfg(test)]", index)
        if marker < 0:
            out.append(text[index:])
            return "".join(out)
        out.append(text[index:marker])
        rest = text[marker + len("#[cfg(test)]"):]
        # A declaration (`mod tests;`) or a body (`mod tests { .. }`).
        # A test-only import or other item is test wiring too: a lowering file
        # that pulls in a helper under #[cfg(test)] must not be reported as
        # reaching it, or the next person adding a test helper gets a failure
        # they cannot explain.
        match = re.match(r"\s*(?:#\[[^\]]*\]\s*)*use\s[^;]*;", rest)
        if match:
            index = marker + len("#[cfg(test)]") + match.end()
            continue
        match = re.match(r"\s*(?:#\[[^\]]*\]\s*)*mod\s+[A-Za-z0-9_]+\s*;", rest)
        if match:
            index = marker + len("#[cfg(test)]") + match.end()
            continue
        match = re.match(r"\s*(?:#\[[^\]]*\]\s*)*mod\s+[A-Za-z0-9_]+\s*\{", rest)
        if not match:
            # Some other cfg(test) item; keep it and move on.
            out.append("#[cfg(test)]")
            index = marker + len("#[cfg(test)]")
            continue
        depth = 0
        position = marker + len("#[cfg(test)]") + match.end() - 1
        while position < len(text):
            if text[position] == "{":
                depth += 1
            elif text[position] == "}":
                depth -= 1
                if depth == 0:
                    position += 1
                    break
            position += 1
        index = position


def module_of(path):
    """`crates/translation-core/src/guest/code_map.rs` -> `guest::code_map`."""
    relative = path[len(WATCHED) + 1:]
    if relative == "lib.rs":
        return ""
    if relative.endswith("/mod.rs"):
        relative = relative[: -len("/mod.rs")]
    elif relative.endswith(".rs"):
        relative = relative[: -len(".rs")]
    return relative.replace("/", "::")


def file_of_module(name):
    if not name:
        return WATCHED + "/lib.rs"
    candidate = WATCHED + "/" + name.replace("::", "/") + ".rs"
    if os.path.exists(candidate):
        return candidate
    candidate = WATCHED + "/" + name.replace("::", "/") + "/mod.rs"
    if os.path.exists(candidate):
        return candidate
    return None


def edges_from(path):
    """Module paths this file declares or imports, as far as the source says."""
    text = strip_test_modules(open(path, encoding="utf-8").read())
    found = set()
    for match in re.finditer(r"(?:^|\n)\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z0-9_]+)\s*;", text):
        found.add(match.group(1))
    for match in re.finditer(r"\buse\s+crate::([A-Za-z0-9_:{}, \n\t]*)", text):
        for part in re.split(r"[,{}]", match.group(1)):
            name = part.strip().split(" as ")[0].strip()
            if name and re.fullmatch(r"[A-Za-z0-9_:]+", name):
                found.add(name)
    return found


def reachable_files():
    """Files reachable from a lowering file, following mod and use."""
    by_module = {}
    for root, _, files in os.walk(WATCHED):
        for name in sorted(files):
            if name.endswith(".rs"):
                full = os.path.join(root, name)
                by_module[module_of(full)] = full
    by_path = {path: module for module, path in by_module.items()}

    seen = set()
    queue = sorted(file for file in by_path if file in LOWERING)
    while queue:
        path = queue.pop()
        if path in seen:
            continue
        seen.add(path)
        module = by_path.get(path)
        if module is None:
            continue
        prefix = module + "::" if module else ""
        for name in edges_from(path):
            for candidate in (prefix + name, name):
                target = by_module.get(candidate)
                if target is None:
                    # `use crate::guest::{code_map, elf}` splits above; also try
                    # trimming to the longest module prefix that exists.
                    parts = candidate.split("::")
                    while parts and by_module.get("::".join(parts)) is None:
                        parts.pop()
                    target = by_module.get("::".join(parts)) if parts else None
                if target is not None and target not in seen:
                    queue.append(target)
    return seen


# Not-lowering files a lowering file does reach today, each with the reason a
# change to it still cannot change emitted code. The reason has to be about the
# emitted bytes, not about the call: `translator.rs` does read
# `TranslationError` and `GuestMemory`, and neither changes what the emitter
# produces.
#
# Every entry here is checked in both directions against the real import graph:
# a not-lowering file that becomes reachable and is not listed fails, and a file
# listed here that is no longer reachable fails too. So this is not an allowlist
# that turns into a disable switch - it is a claim the code has to keep true.
REACHABLE = {
    "crates/translation-core/src/error.rs": "the emitter returns TranslationError; a refusal is never a cached translation",
    "crates/translation-core/src/memory.rs": "the emitter reads guest words through GuestMemory; the bytes it emits do not depend on how they are read",
    "crates/translation-core/src/code_cache.rs": "code_cache imports the constant from the emitter, not the other way round; it is in the graph through a use edge the scan follows in both directions",
    "crates/translation-core/src/guest/elf.rs": "code_map is handed an image built by the loader; the map decides bodies, the loader does not",
}


def reachability_failures():
    reached = reachable_files()
    newly_reachable = sorted(
        path
        for path in reached
        if path in NOT_LOWERING and path not in REACHABLE
    )
    stale = sorted(
        path for path in REACHABLE if path in NOT_LOWERING and path not in reached
    )
    failures = []
    if newly_reachable:
        failures.append(
            "these files are classified not-lowering and a lowering file now reaches them:\n"
            + "\n".join("  " + path for path in newly_reachable)
            + "\n  If it can change emitted code, move it to LOWERING and bump " + CONSTANT
            + " in the same change. If it cannot, add it to REACHABLE with the reason. "
            "The classification is a claim about the code, and the code just changed."
        )
    if stale:
        failures.append(
            "these files are listed as reachable from a lowering file and no longer are:\n"
            + "\n".join("  " + path for path in stale)
            + "\n  A stale claim in a classification list is how the list stops being read. "
            "Remove the entry."
        )
    return failures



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


def default_branch_ref():
    """The default branch as this clone names it, or None.

    A local `main` counts: the refusal cases build a repository with a branch and
    no remote, and the rule they exercise is about the default branch, not about
    how it is spelled.
    """
    for candidate in ("origin/main", "origin/HEAD", "main"):
        if subprocess.run(
            ["git", "rev-parse", "--verify", "--quiet", candidate + "^{commit}"],
            capture_output=True,
            text=True,
            check=False,
        ).returncode == 0:
            return candidate
    return None


def comparison_base(base, explicit):
    """The commit to measure the diff from, and why it is not the base itself.

    An explicit `--base` is used as given: a caller who names a commit is asking
    about that commit, and the refusal cases are written that way. A base the
    environment supplied is the push's previous tip, which is only the merge's
    base when the push went to the default branch.
    """
    if explicit:
        return base, ""
    default = default_branch_ref()
    if default is None:
        return base, ""
    head = git("rev-parse", "HEAD").strip()
    on_default = subprocess.run(
        ["git", "merge-base", "--is-ancestor", head, default],
        capture_output=True,
        text=True,
        check=False,
    ).returncode == 0
    if on_default:
        return base, ""
    merged = git("merge-base", default, "HEAD").strip()
    if not merged or merged == base:
        return base, ""
    return merged, (
        "cache version: the base " + base[:12] + " is this branch's own previous head, so "
        "it names only the newest commit. Measuring from the merge-base with " + default
        + " (" + merged[:12] + ") instead: the claim is about what the merge does, and a "
        "bump that follows its own lowering change is correct on the branch even though "
        "the newest commit carries only the bump.\n"
    )


def resolve_base(explicit):
    if explicit:
        return explicit
    # The base the push started from, when a workflow knows it. The same variable
    # check-commit-identity.py reads: on a push to main the branch pointer IS the
    # commit being pushed, so origin/main gives an empty range and this check would
    # pass on a diff that does not exist. On a push to any other branch this is the
    # branch's own previous head, and comparison_base() is what turns it into the
    # merge's base; it is not used as a comparison revision on its own.
    for variable in ("CACHE_VERSION_BASE", "COMMIT_IDENTITY_BASE"):
        from_environment = os.environ.get(variable)
        if from_environment and subprocess.run(
            ["git", "rev-parse", "--verify", "--quiet", from_environment],
            capture_output=True, text=True, check=False,
        ).returncode == 0:
            return from_environment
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
    base, note = comparison_base(base, bool(arguments.base))
    if note:
        print(note, end="")
    merge_base = git("merge-base", base, "HEAD").strip()
    if not merge_base:
        sys.exit("cache version check: " + base + " and HEAD have no merge base")
    # A base that resolves to HEAD itself is the nastier half of having no base at
    # all: the clone looks complete, the check runs, and the diff it reads is empty.
    # Nothing lowering changed is then a true statement about an empty set, which
    # reads exactly like a tree that was checked.
    head_sha = git("rev-parse", "HEAD").strip()
    # Only when the tree is clean as well: a working tree with uncommitted changes is a
    # real diff against HEAD and a legitimate thing to check before committing.
    dirty = git("status", "--porcelain").strip()
    if merge_base == head_sha and not dirty:
        sys.exit(
            "cache version check: the base " + base + " resolves to HEAD itself ("
            + head_sha[:12] + "), so the diff is empty and nothing was checked. "
            "Pass --base REF, or set CACHE_VERSION_BASE or COMMIT_IDENTITY_BASE to the "
            "commit the work started from. A local main pointing at your own branch is "
            "the usual cause."
        )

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

    failures.extend(reachability_failures())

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
