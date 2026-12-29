#!/usr/bin/env python3
"""Compare qemu's answers from zlib's own code with the values the Rust test pins.

Reads the 32 bytes the aarch64 caller writes - four little-endian u64 adler32
results, in the order empty, one byte, "hello world", 6000 x 'x' - and checks
them against the same four constants `crates/translation-core/tests/zlib_adler32.rs`
asserts. The constants are written here as literals on purpose: if they ever
disagree with the Rust test, this check has to fail rather than follow it.

Usage: zlib-oracle-check.py <binary-output-file>
"""

import struct
import sys

EXPECTED = [
    ("empty", 0x1),
    ("one byte", 0x00620062),
    ("hello world", 0x1A0B045D),
    ("6000 x 'x'", 0x1DA4FD17),
]


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    raw = open(sys.argv[1], "rb").read()
    if len(raw) != 32:
        print(f"expected 32 bytes of results, got {len(raw)}", file=sys.stderr)
        return 1
    values = struct.unpack("<4Q", raw)
    failures = 0
    for (label, expected), got in zip(EXPECTED, values):
        if got == expected:
            print(f"ok    {label}: {got:#x}")
        else:
            failures += 1
            print(f"FAIL  {label}: qemu said {got:#x}, zlib says {expected:#x}")
    if failures:
        print(f"{failures} of {len(EXPECTED)} differ")
        return 1
    print("qemu and the pinned zlib values agree on all four inputs")
    return 0


if __name__ == "__main__":
    sys.exit(main())
