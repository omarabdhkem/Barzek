#!/usr/bin/env bash
#
# Every check a merge has to pass. CI runs this script and nothing else, so the
# local gate and the CI gate are the same gate; before that they were two lists
# and they drifted, which is how a pull request went up with a stale cache
# version after a green local run.
#
# The order is the point as much as the list. A format or docs failure costs a
# second and a full test run costs minutes, so the cheap ones come first; and
# every step's exit status is read, because a check that runs and is not read
# certifies nothing. `scripts/check.sh && git commit ...` is the shape: the
# commit does not happen if any check did not pass.
#
# The one thing this cannot do locally is install the aarch64 oracle toolchain:
# that step downloads a pinned qemu-user-static archive over the network, which
# is a property of the runner and not of the tree. It stays in
# `.github/workflows/rust-ci.yml`'s differential job, and the oracle tests here
# run without it - they exercise what they can without the binary and say so.
#
# Usage:
#   scripts/check.sh          everything, on a clean build of the crate under
#                             change
#   scripts/check.sh --fast   the same minus the slow steps, for the loop
#                             between commits: no release build, no release
#                             tests, no bench build, no differential suite, and
#                             no clean
#
# What each mode guarantees:
#
#   default   `cargo clean -p translation-core` in both profiles before anything
#             runs, so every test is compiled against the sources in the tree.
#             This is the mode CI runs and the mode a bundle is cut on.
#   --fast    no clean. It can report green on a stale artifact: a test binary
#             from before an edit, a fingerprint that looks fresh because the
#             edit and the build landed in the same second, or a release rlib
#             from an older enum while the debug one is current. All three have
#             happened here. The opt-out is typed on purpose - the safe path is
#             the one you get by asking for nothing.
#
set -euo pipefail

cd "$(dirname "$0")/.."

fast=0
mode=full
case "${1:-}" in
  "") ;;
  --fast) fast=1 ;;
  --identity) mode=identity ;;
  --claims) mode=claims ;;
  --encodings) mode=encodings ;;
  *)
    echo "usage: $0 [--fast|--identity|--claims|--encodings]" >&2
    exit 2
    ;;
esac

step() {
  printf '\n== %s\n' "$1"
}

# One definition per step, and every workflow that runs a step calls this file
# with a mode rather than repeating the step. The workflows used to carry their
# own copies of fmt, clippy and the tests, and a copy that is edited in one place
# is how the CI gate and the local gate come to disagree while both look green.
if [ "$mode" = identity ]; then
  step "commit identity: every commit in the range being pushed is authored by the owner"
  python3 scripts/check-commit-identity.py
  step "commit identity: the check itself refuses a stranger and reports an empty range"
  python3 scripts/test-check-commit-identity.py
  exit 0
fi

if [ "$mode" = claims ]; then
  step "claims: every row is signed"
  python3 scripts/gen-claims-tex.py --strict
  step "claims: every figure is in the document it cites"
  python3 scripts/check-claims.py
  step "claims: no registered figure is typed into the paper"
  python3 scripts/check-typed-figures.py
  step "claims: the committed macros are what the register generates"
  if ! git diff --quiet -- docs/research/claims.tex; then
    echo "docs/research/claims.tex is stale: run 'make -f Makefile.paper claims' and commit the result." >&2
    git diff -- docs/research/claims.tex | head -40
    exit 1
  fi
  exit 0
fi

if [ "$mode" = encodings ]; then
  step "encodings: every fixture decodes to the words the oracle names"
  # `bash -e` does not look inside a pipeline: without pipefail the step would
  # take `tee`'s status and a failing fixture would go green. The guard asserts
  # what the step means rather than only what it hopes - at least one word
  # verified, at least one seen, zero failed - so a change to the check's output
  # cannot reopen the hole where a gate runs and proves nothing.
  set -o pipefail
  python3 scripts/check-encodings.py | tee /tmp/encodings.txt
  if ! grep -Eq '^[1-9][0-9]* verified of [1-9][0-9]* words, [0-9]+ unverified, 0 failed$' /tmp/encodings.txt; then
    echo "the summary is not 'N verified of M words, U unverified, 0 failed' with N and M non-zero; read /tmp/encodings.txt." >&2
    exit 1
  fi
  exit 0
fi

# Cargo decides freshness from mtimes, and an edit that lands in the same second
# as a build can be judged older than the build: the artifact is then reused and
# the run prints the previous edit's result. Cleaning does not always clear it,
# because the fingerprint and the artifact can both be rewritten inside that
# second. So the binaries are built first, compared against every source file in
# the tree, and only then run: a green run means the sources in the tree.
build_tests() {
  local profile="${1:-}"
  local log="$2"
  # shellcheck disable=SC2086
  cargo test --workspace --locked ${profile:+$profile} --no-run --message-format=json > "$log"
  python3 scripts/check-artifact-freshness.py --build-log "$log" --root .
}

if [ "$fast" -eq 0 ]; then
  step "clean: both profiles of the crate under change"
  cargo clean -p translation-core
  cargo clean -p translation-core --release
fi

step "docs index: every page under docs/ is linked from the index"
python3 scripts/check-docs-index.py

step "refusal tests: every check in the harness refuses a defect and passes the truth"
python3 scripts/refusal-tests.py

step "docs attributions: a page that declares one run names no other commit as current"
python3 scripts/check-doc-attributions.py

step "instruction forms: every label in the faulting-PC table agrees with capstone"
python3 scripts/check-instruction-forms.py

step "artifact figures: a page states the size and digest the object has"
python3 scripts/check-artifact-figures.py

step "claims: every registered figure is in the document it cites"
python3 scripts/check-claims.py

step "cache version: a change to what the cache key describes bumps it, and nothing else does"
python3 scripts/check-cache-version.py

step "programs lock: every pinned corpus program names a url, a size and its checksums"
# This ran nowhere before: it was written with the corpus lock and no workflow
# or gate step called it, so a program pin could rot without anything going
# red. It reads a small table, so it costs nothing to keep here.
python3 scripts/check-programs-lock.py

step "the engine names no consumer"
scripts/check-core-seam.sh

step "version: the workspace version matches the newest tag"
# A shallow checkout carries no tags, and the check refuses to pass without one
# rather than skipping: a version that can drift is what produced the
# 0.6.0-under-v1.0.0 mismatch.
git fetch --tags --force --quiet origin || true
python3 scripts/check-version.py

step "commit identity: every commit in the range being pushed is authored by the owner"
# Prose until 31 December 2026: the rule was stated as a requirement, nothing read
# the author field, and nine commits had already been credited to a stranger's
# profile. This reads the author of the commits being pushed and nothing else, and
# it refuses to pass when it cannot see them rather than skipping.
python3 scripts/check-commit-identity.py

step "commit identity: the check itself refuses a stranger and reports an empty range"
# The check passes on an empty range, and an empty range is what a caller gets
# by accident: the fallback is origin/main, which is HEAD after checkout on a
# push. So the check is tested rather than trusted - three throwaway
# repositories, one stranger's commit, one of the owner's, one empty.
python3 scripts/test-check-commit-identity.py

step "format"
cargo fmt --all -- --check

step "build debug"
cargo build --workspace --locked

step "clippy"
cargo clippy --workspace --all-targets --locked -- -D warnings

# The proxy-bridge cross-compilation tests skip when no cross toolchain is
# present, and a skip that nobody notices is how a test stops being run. The
# requirement is therefore "when the toolchain is there, it must be used": CI
# has clang, so on CI these tests run or the gate fails; a workstation without
# clang skips them and says so in the log rather than failing on a tool it
# cannot install.
# CI sets this in the workflow as well, and that is the belt to this brace: a
# runner that lost clang would otherwise take the skip path and report a green
# run that tested less. Set here too when the toolchain is present, so a
# developer with clang gets the strict run without having to remember a flag.
if [ "${OEM_REQUIRE_CROSS_TOOLCHAIN:-}" = "1" ] || command -v clang >/dev/null 2>&1; then
  export OEM_REQUIRE_CROSS_TOOLCHAIN=1
else
  echo "note: clang is not in PATH, so the cross-compilation tests will skip"
fi

step "tests: build, then every test binary must be newer than the tree"
build_tests "" "$(mktemp)"

step "tests"
cargo test --workspace --locked

step "decoder coverage"
python3 scripts/check-coverage.py

if [ "$fast" -eq 0 ]; then
  step "build release"
  cargo build --workspace --release --locked

  # The release profile carries overflow-checks = true on purpose, set in the
  # workspace Cargo.toml. Do not turn it off for speed: a release run that cannot
  # panic the way debug does is a green run that measured less than it claims.
  step "tests (release): build, then every test binary must be newer than the tree"
  build_tests "--release" "$(mktemp)"

  step "tests (release)"
  cargo test --workspace --release --locked

  step "benches build"
  cargo bench --workspace --no-run --locked

  step "differential: the reference interpreter against the translator"
  cargo test -p translation-core --test differential --locked
  cargo test -p translation-core --test randomized_oracle --locked
fi

printf '\nall checks passed\n'
