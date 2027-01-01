#!/usr/bin/env bash
# Build scripts/control-lib/control.so and assert the properties the roadmap
# names, so that a reviewer without an aarch64 toolchain does not have to check
# them by reading. Every assertion fails loudly with a named reason; none of
# them is a warning.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source_file="$here/control.c"
object_file="$here/control.so"
digest_file="$here/control.so.sha256"

clang="${CLANG:-clang}"
ld="${LD_LLD:-ld.lld}"
readelf="${READELF:-readelf}"

for tool in "$clang" "$ld" "$readelf"; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "build-control-lib: missing tool '$tool'; the control object cannot be built or checked here." >&2
        echo "build-control-lib: the committed control.so and its digest are what a run needs; this script is only how they are made." >&2
        exit 3
    fi
done

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The control has to be code the engine can translate, or it measures the
# translator's instruction coverage instead of the harness's run path. At -O2
# clang vectorised control_memory_copy's byte loop into a SIMD load/store the
# translator refuses (0xfc408542), which made the control fail for a reason that
# has nothing to do with whether the harness works. Scalar by construction is the
# property this control needs; instruction coverage is measured by the corpus.
"$clang" --target=aarch64-linux-gnu -O2 -fPIC -ffreestanding -nostdlib \
    -fno-vectorize -fno-slp-vectorize \
    -fno-stack-protector -fno-asynchronous-unwind-tables -c "$source_file" -o "$work/control.o"
"$ld" -shared --no-undefined --fatal-warnings -o "$work/control.so" "$work/control.o"

fail() {
    echo "build-control-lib: FAILED: $1" >&2
    exit 1
}

# 1. No DT_NEEDED: the object must load with no libc behind it.
if "$readelf" -d "$work/control.so" | grep -q 'NEEDED'; then
    "$readelf" -d "$work/control.so" | grep 'NEEDED' >&2
    fail "the object has a DT_NEEDED entry, so it depends on a library the engine may not have loaded"
fi

# 2. No TLS relocation of any model.
if "$readelf" -r "$work/control.so" | grep -Eqi 'TLS'; then
    "$readelf" -r "$work/control.so" | grep -Ei 'TLS' >&2
    fail "the object has a TLS relocation, which the engine applies only after thread setup exists"
fi

# 3. Every relocation type is one the engine can apply before IRELATIVE.
unexpected="$("$readelf" -r "$work/control.so" | awk '/R_AARCH64_/ {for (i = 1; i <= NF; i++) if ($i ~ /^R_AARCH64_/) print $i}' | sort -u \
    | grep -vE '^(R_AARCH64_RELATIVE|R_AARCH64_ABS64|R_AARCH64_GLOB_DAT|R_AARCH64_JUMP_SLOT)$' || true)"
if [ -n "$unexpected" ]; then
    echo "$unexpected" >&2
    fail "the object has relocation types outside RELATIVE, ABS64, GLOB_DAT and JUMP_SLOT"
fi

# 4. All five exports are present and defined.
missing=""
for symbol in control_sum_six control_nested_call control_memory_copy control_bit_branches control_condition_matrix; do
    if ! "$readelf" --dyn-syms -W "$work/control.so" | awk '{print $8}' | grep -qx "$symbol"; then
        missing="$missing $symbol"
    fi
done
if [ -n "$missing" ]; then
    fail "the object does not export:$missing"
fi

cp "$work/control.so" "$object_file"
( cd "$here" && sha256sum control.so > control.so.sha256 )

echo "build-control-lib: checks passed: 4 of 4 (no DT_NEEDED; no TLS relocation; relocation types within RELATIVE/ABS64/GLOB_DAT/JUMP_SLOT; all five exports present)"
echo "build-control-lib: built $object_file"
echo "build-control-lib: $(cat "$digest_file")"
"$readelf" -d "$object_file" | sed -n '1,12p'
