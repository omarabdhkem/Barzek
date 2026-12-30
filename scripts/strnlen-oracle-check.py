#!/usr/bin/env python3
"""Compare qemu's answers for glibc's `strnlen` with the engine's.

The two sides run the same bytes: qemu executes the 184-byte body cut from the
pinned libc inside a freestanding aarch64 program, and the engine runs the same
fixture through `tests/strnlen_arm64.rs`, on both backends. Neither side's
numbers are pinned here; the comparison is between two implementations at run
time, which is the only check that can see a mistake the engine's two backends
share.

Inputs:
  <answers.bin>   one little-endian u64 per case from the qemu caller, in the
                  order the caller asks them: the length `strnlen` answers.
  <engine.txt>    the `report_the_answers_for_the_oracle_harness` output.

Exit status is 0 when every case agrees, 1 otherwise.
"""

import re
import struct
import sys

ENGINE_LINE = re.compile(
    r"engine case (\d+) maxlen (\d+): translator (\d+) interpreter (\d+)"
)

# One case per branch the body has: the terminator inside the first vector, a
# terminator in a later vector, `maxlen` exhausted, `maxlen` zero, the empty
# string, and a terminator on the vector boundary.
CASES = 8


def main() -> int:
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    data = open(sys.argv[1], "rb").read()
    if len(data) != CASES * 8:
        raise SystemExit(f"{sys.argv[1]}: expected {CASES * 8} bytes, found {len(data)}")
    qemu = struct.unpack(f"<{CASES}Q", data)
    engine = {}
    for line in open(sys.argv[2]):
        match = ENGINE_LINE.search(line)
        if match:
            engine[int(match.group(1))] = (
                int(match.group(2)),
                int(match.group(3)),
                int(match.group(4)),
            )
    if sorted(engine) != list(range(CASES)):
        raise SystemExit(f"{sys.argv[2]}: expected {CASES} cases, found {sorted(engine)}")
    failed = 0
    for index, want in enumerate(qemu):
        maxlen, translated, interpreted = engine[index]
        agree = translated == want and interpreted == want
        failed += 0 if agree else 1
        print(
            f"maxlen {maxlen}: qemu {want} translator {translated} "
            f"interpreter {interpreted} {'ok' if agree else 'MISMATCH'}"
        )
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
