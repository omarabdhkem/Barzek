#!/usr/bin/env bash
#
# Every check a merge has to pass, in the order that fails cheapest first, and
# the whole thing stops at the first failure.
#
# The order is the point as much as the list. A format or docs failure costs a
# second and a full test run costs minutes, so the cheap ones come first; and
# every step's exit status is read, because a check that runs and is not read
# certifies nothing. `scripts/check.sh && git commit ...` is the shape: the
# commit does not happen if any check did not pass.
#
# Usage:
#   scripts/check.sh          everything, including the release tests and the
#                             bench build
#   scripts/check.sh --fast   the same minus the two slow steps, for the loop
#                             between commits
#
set -euo pipefail

cd "$(dirname "$0")/.."

fast=0
if [ "${1:-}" = "--fast" ]; then
  fast=1
elif [ "$#" -gt 0 ]; then
  echo "usage: $0 [--fast]" >&2
  exit 2
fi

step() {
  printf '\n== %s\n' "$1"
}

step "docs index: every page under docs/ is linked from the index"
python3 scripts/check-docs-index.py

step "docs attributions: a page that declares one run names no other commit as current"
python3 scripts/check-doc-attributions.py

step "claims: every registered figure is in the document it cites"
python3 scripts/check-claims.py

step "cache version: a change to what the cache key describes bumps it, and nothing else does"
python3 scripts/check-cache-version.py

step "the engine names no consumer"
scripts/check-core-seam.sh

step "format"
cargo fmt --all -- --check

step "clippy"
cargo clippy --workspace --all-targets --locked -- -D warnings

step "tests"
cargo test --workspace --locked

if [ "$fast" -eq 0 ]; then
  step "tests (release)"
  cargo test --workspace --release --locked

  step "benches build"
  cargo bench --workspace --no-run --locked
fi

printf '\nall checks passed\n'
