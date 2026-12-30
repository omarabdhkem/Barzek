#!/usr/bin/env python3
"""Compare qemu's answers for glibc's `jrand48_r` with the engine's.

The two sides run the same bytes: qemu executes the two bodies cut from the
pinned libc in a freestanding aarch64 program, and the engine runs the same two
fixtures through `tests/jrand48_r_arm64.rs`. Neither side's numbers are pinned
here - the comparison is between two implementations at run time, which is the
point: qemu is the outside implementation, and it is the only part of this leg
that can be wrong independently of the engine.

Inputs:
  <results.bin>    six little-endian u64 from the qemu caller: for each of the
                   two calls, the return value, the `long int` result, and the
                   48-bit state it left.
  <engine.txt>     the `report_the_answers_for_the_oracle_harness` output.

Exit status is 0 when every field agrees, 1 otherwise.
"""

import re
import struct
import sys

FIELDS = ("returned", "result", "state")
# The harness writes the test's name without a trailing newline, so the first
# line a test prints arrives on the end of it. The pattern is searched for
# anywhere in the line rather than anchored.
ENGINE_LINE = re.compile(
    r"engine call (\d+): returned (0x[0-9a-f]+) result (0x[0-9a-f]+) state (0x[0-9a-f]+)"
)


def read_qemu(path: str) -> dict:
    data = open(path, "rb").read()
    if len(data) != 6 * 8:
        raise SystemExit(f"{path}: expected 48 bytes, found {len(data)}")
    values = struct.unpack("<6Q", data)
    return {
        index + 1: dict(zip(FIELDS, values[index * 3 : index * 3 + 3]))
        for index in range(2)
    }


def read_engine(path: str) -> dict:
    answers = {}
    for line in open(path):
        match = ENGINE_LINE.search(line)
        if match:
            answers[int(match.group(1))] = {
                "returned": int(match.group(2), 16),
                "result": int(match.group(3), 16),
                "state": int(match.group(4), 16),
            }
    return answers


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    qemu = read_qemu(sys.argv[1])
    engine = read_engine(sys.argv[2])
    if sorted(engine) != [1, 2]:
        print(f"{sys.argv[2]}: expected the two engine calls, found {sorted(engine)}")
        return 1

    failures = 0
    print(f"{'call':<5} {'field':<9} {'qemu':>16} {'engine':>16}  verdict")
    for call in (1, 2):
        for field in FIELDS:
            want = qemu[call][field]
            got = engine[call][field]
            verdict = "ok" if want == got else "MISMATCH"
            if want != got:
                failures += 1
            print(f"{call:<5} {field:<9} {want:#16x} {got:#16x}  {verdict}")
    print()
    if failures:
        print(f"{failures} of {2 * len(FIELDS)} fields disagree with qemu")
        return 1
    print(f"all {2 * len(FIELDS)} fields agree with qemu")
    return 0


if __name__ == "__main__":
    sys.exit(main())
