#!/usr/bin/env bash
#
# The engine names no consumer.
#
# `translation-core` is the shared core: `proxy-bridge` (the Android
# NativeBridge) and Maabar (the program runner) are two shells over it, and the
# dependency runs one way - shell to core. A core that depends on, imports, or
# reads the source of either one has the arrow backwards, and Cargo will happily
# allow the cycle through a dev-dependency or a benchmark until somebody removes
# the evidence.
#
# The rule is enforced here rather than in a document because a rule nothing
# checks is a rule that comes back. Doc comments may name the consumers - that is
# how a reader learns what re-exports these types - so only code counts:
#
#   1. the manifest: no `proxy-bridge` or `maabar` dependency of any kind
#   2. the sources: no `use proxy_bridge` / `use maabar`
#   3. the sources: no `include_str!` that reaches outside the crate
#
set -euo pipefail

cd "$(dirname "$0")/.."

status=0

if grep -nE '^\s*(proxy-bridge|maabar)\s*=|path\s*=\s*"\.\./(proxy-bridge|maabar)"' \
    crates/translation-core/Cargo.toml; then
  echo "translation-core/Cargo.toml depends on a consumer (above)" >&2
  status=1
fi

if grep -rnE '^\s*use (proxy_bridge|maabar)\b' crates/translation-core/src crates/translation-core/benches; then
  echo "translation-core imports a consumer (above)" >&2
  status=1
fi

if grep -rnE 'include_str!\(\s*"\.\./\.\./' crates/translation-core/src crates/translation-core/benches; then
  echo "translation-core reads a file outside its own crate (above)" >&2
  status=1
fi

if [ "$status" -eq 0 ]; then
  echo "the engine names no consumer"
fi

exit "$status"
