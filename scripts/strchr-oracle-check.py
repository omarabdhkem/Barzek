#!/usr/bin/env python3
"""Compare qemu's answers for glibc's `strchr` with the engine's.

The two sides run the same bytes: qemu executes the 172-byte body cut from the
pinned libc inside a freestanding aarch64 program, and the engine runs the same
fixture through `tests/strchr_arm64.rs`, on both backends. Neither side's
numbers are pinned here; the comparison is between two implementations at run
time, which is the point, because a differential between the engine's own
backends cannot see a mistake they share in the decoder. One already did: every
needle answered the terminator until the general `DUP` form was decoded as the
element one.

Inputs:
  <answers.bin>   three little-endian u64 from the qemu caller, one per needle
                  in the order the caller searches them: the offset from the
                  haystack, or u64::MAX when the byte is absent. The caller
                  reports offsets rather than addresses because the engine's
                  haystack is at a fixed guest address and qemu's is wherever
                  the loader put it; the offset is the same quantity on both
                  sides.
  <engine.txt>    the `report_the_answers_for_the_oracle_harness` output.

Exit status is 0 when every case agrees, 1 otherwise.
"""

import re
import struct
import sys

u64_MAX = (1 << 64) - 1

ENGINE_LINE = re.compile(
    r"engine needle (0x[0-9a-f]+): translator (0x[0-9a-f]+) interpreter (0x[0-9a-f]+)"
)
BASE_LINE = re.compile(r"engine haystack (0x[0-9a-f]+)")


def main() -> int:
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    data = open(sys.argv[1], "rb").read()
    if len(data) != 3 * 8:
        raise SystemExit(f"{sys.argv[1]}: expected 24 bytes, found {len(data)}")
    qemu = struct.unpack("<3Q", data)
    engine = {}
    base = None
    for line in open(sys.argv[2]):
        match = BASE_LINE.search(line)
        if match:
            base = int(match.group(1), 16)
        match = ENGINE_LINE.search(line)
        if match:
            engine[int(match.group(1), 16)] = (
                int(match.group(2), 16),
                int(match.group(3), 16),
            )
    if base is None:
        raise SystemExit(f"{sys.argv[2]}: no haystack base in the engine output")
    needles = (0x68, 0x64, 0x7A)
    if sorted(engine) != sorted(needles):
        raise SystemExit(f"{sys.argv[2]}: expected three cases, found {sorted(engine)}")
    failed = 0
    for needle, want in zip(needles, qemu):
        translated, interpreted = engine[needle]
        # The engine answers an address, the caller an offset; a null pointer on
        # the engine's side is the caller's u64::MAX.
        offset = (
            lambda address: u64_MAX if address == 0 else address - base
        )
        got = (offset(translated), offset(interpreted))
        agree = got[0] == want and got[1] == want
        failed += 0 if agree else 1
        print(
            f"needle 0x{needle:02x}: qemu offset 0x{want:016x} translator 0x{got[0]:016x} "
            f"interpreter 0x{got[1]:016x} {'ok' if agree else 'MISMATCH'}"
        )
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
