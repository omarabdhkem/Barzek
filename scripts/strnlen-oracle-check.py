#!/usr/bin/env python3
"""Compare qemu's answers for glibc's `strnlen` with the engine's.

The two sides run the same bytes: qemu executes the 184-byte body cut from the
pinned libc inside a freestanding aarch64 program, and the engine runs the same
fixture through `tests/strnlen_arm64.rs`, on both backends. Neither side's
numbers are pinned here; the comparison is between two implementations at run
time, which is the only check that can see a mistake the engine's two backends
share.

Inputs:
  <answers.bin>   three little-endian u64 from the qemu caller, one per case in
                  the order the caller asks them: `maxlen` 32, 11 and 4 over
                  "hello world\\0", so the answers are the lengths 11, 11 and 4.
  <engine.txt>    the `report_the_answers_for_the_oracle_harness` output.

Exit status is 0 when every case agrees, 1 otherwise.
"""

import re
import struct
import sys

ENGINE_LINE = re.compile(
    r"engine maxlen (\d+): translator (\d+) interpreter (\d+)"
)

MAXLENS = (32, 11, 4)


def main() -> int:
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    data = open(sys.argv[1], "rb").read()
    if len(data) != 3 * 8:
        raise SystemExit(f"{sys.argv[1]}: expected 24 bytes, found {len(data)}")
    qemu = struct.unpack("<3Q", data)
    engine = {}
    for line in open(sys.argv[2]):
        match = ENGINE_LINE.search(line)
        if match:
            engine[int(match.group(1))] = (int(match.group(2)), int(match.group(3)))
    if sorted(engine) != sorted(MAXLENS):
        raise SystemExit(f"{sys.argv[2]}: expected three cases, found {sorted(engine)}")
    failed = 0
    for maxlen, want in zip(MAXLENS, qemu):
        translated, interpreted = engine[maxlen]
        agree = translated == want and interpreted == want
        failed += 0 if agree else 1
        print(
            f"maxlen {maxlen}: qemu {want} translator {translated} "
            f"interpreter {interpreted} {'ok' if agree else 'MISMATCH'}"
        )
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
