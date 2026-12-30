#!/usr/bin/env python3
"""Compare qemu's answer for `netname2host` with the engine's.

Step 5 of `docs/MILESTONE-ADVANCED-SIMD.md` runs one call through six bodies cut
from the pinned libc: `netname2host` at `0x133e00`, calling `strchr` twice and
`strncpy` once, with `strncpy` calling `strnlen` and reaching the two unnamed
bodies at `0xa3300` and `0xa3d00`. qemu executes the same six bodies natively in
a freestanding aarch64 program; the engine runs the same call through
`tests/netname2host_arm64.rs`, on both backends. Neither side's numbers are
pinned here; the comparison is between two implementations at run time, which is
the only check that can see a mistake the engine's two backends share.

The answer is a pair: the return value, and the 64-byte host buffer. The buffer
is compared byte for byte, including the zeros `strncpy` pads with, the zero the
body writes at `host[length]`, and the bytes past it that must not be touched.

Inputs:
  <answers.bin>   eight little-endian bytes of return value followed by the
                  64-byte host buffer, from `scripts/netname2host-oracle-caller.py`
                  run under qemu.
  <engine.txt>    the `report_the_answers_for_the_oracle_harness` output.

Exit status is 0 when both backends agree with qemu, 1 otherwise.
"""

import re
import struct
import sys

RETURN_BYTES = 8
HOST_BYTES = 64

ENGINE_LINE = re.compile(r"engine (translator|interpreter) return (\d+) host ([0-9a-f]+)")


def main() -> int:
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    data = open(sys.argv[1], "rb").read()
    expected = RETURN_BYTES + HOST_BYTES
    if len(data) != expected:
        raise SystemExit(f"{sys.argv[1]}: expected {expected} bytes, found {len(data)}")
    qemu_return = struct.unpack("<Q", data[:RETURN_BYTES])[0]
    qemu_host = data[RETURN_BYTES:]
    engine = {}
    for line in open(sys.argv[2]):
        match = ENGINE_LINE.search(line)
        if match:
            engine[match.group(1)] = (int(match.group(2)), bytes.fromhex(match.group(3)))
    if sorted(engine) != ["interpreter", "translator"]:
        raise SystemExit(f"{sys.argv[2]}: expected both backends, found {sorted(engine)}")
    failed = 0
    for backend in ("translator", "interpreter"):
        returned, host = engine[backend]
        same_return = returned == qemu_return
        same_host = host == qemu_host
        failed += 0 if (same_return and same_host) else 1
        print(
            f"{backend}: return {returned} (qemu {qemu_return}) "
            f"host {'same' if same_host else 'DIFFERS'}"
        )
        if not same_host:
            print(f"  qemu   {qemu_host.hex()}")
            print(f"  engine {host.hex()}")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
