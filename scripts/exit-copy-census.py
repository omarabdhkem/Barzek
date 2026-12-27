"""Count the register-file writeback copies in a translated corpus dump.

The translator can emit one epilogue per exit path, or one per block that every
exit jumps to. `real_coverage --dump <path>` writes the x86_64 bytes of every
function a run lowers, in the order it lowers them; this reads two such dumps,
disassembles them, and reports the numbers the shape change is judged on:

    python3 scripts/exit-copy-census.py inline.bin shared.bin

Each dump is disassembled with `objdump -D -b binary -m i386:x86-64`. An
instruction is counted as part of the writeback copy when it is a `mov` from a
frame slot into a register that the next instruction stores to the same
displacement off the context pointer (`mov disp(%rsp),%reg` then
`mov %reg,disp(%r11)`), which is what the copy does for each of the 33 slots.
Copies are counted as contiguous runs of those pairs, and the frame is the one
`crates/translation-core/src/translator.rs` defines: 328 bytes, guest X0..X30 at
0..240, SP at 248, NZCV at 256, context at 264.

The point of counting runs rather than pairs is that a pair count alone cannot
tell one copy of 33 slots from 33 copies of one slot.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

FRAME_SIZE = 328
CONTEXT_SLOT = 264
LINE = re.compile(r"^\s*([0-9a-f]+):\t((?:[0-9a-f]{2} )+)\t(\S+)\s*(.*)$")


def disassemble(path: Path) -> list[tuple[str, str]]:
    result = subprocess.run(
        ["objdump", "-D", "-b", "binary", "-m", "i386:x86-64", str(path)],
        capture_output=True,
        text=True,
        check=True,
    )
    instructions = []
    for line in result.stdout.splitlines():
        match = LINE.match(line)
        if match:
            instructions.append((match.group(3), match.group(4).strip()))
    return instructions


def displacement(operand: str, base: str) -> int | None:
    match = re.search(r"(-?0x[0-9a-f]+)?\(%" + base + r"\)", operand)
    if match is None:
        return None
    return int(match.group(1), 16) if match.group(1) else 0


def census(path: Path) -> tuple[int, int]:
    """(instructions, writeback copies) for one dump."""
    instructions = disassemble(path)
    copies = 0
    in_copy = False
    index = 0
    while index < len(instructions):
        mnemonic, operands = instructions[index]
        operands_list = [part.strip() for part in operands.split(",")] if operands else []
        is_copy_load = (
            mnemonic.startswith("mov")
            and len(operands_list) == 2
            and (source := displacement(operands_list[0], "rsp")) is not None
            and 0 <= source < FRAME_SIZE
            and re.fullmatch(r"%\w+", operands_list[1]) is not None
        )
        if is_copy_load and index + 1 < len(instructions):
            next_mnemonic, next_operands = instructions[index + 1]
            next_list = [part.strip() for part in next_operands.split(",")]
            if (
                next_mnemonic.startswith("mov")
                and len(next_list) == 2
                and next_list[0] == operands_list[1]
                and displacement(next_list[1], "r11") == source
            ):
                if not in_copy:
                    copies += 1
                in_copy = True
                index += 2
                continue
        in_copy = False
        index += 1
    return len(instructions), copies


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print(__doc__)
        return 2
    rows = []
    for label, name in (("inline", argv[1]), ("shared", argv[2])):
        path = Path(name)
        instructions, copies = census(path)
        rows.append((label, path.stat().st_size, instructions, copies))
        print(f"{label:7} {path}  {path.stat().st_size} bytes, {instructions} instructions, {copies} copies")
    (_, inline_bytes, inline_instructions, inline_copies) = rows[0]
    (_, shared_bytes, shared_instructions, shared_copies) = rows[1]
    if inline_instructions:
        print(
            f"removed  {inline_instructions - shared_instructions} instructions "
            f"({100 * (inline_instructions - shared_instructions) / inline_instructions:.1f}%), "
            f"{inline_bytes - shared_bytes} bytes "
            f"({100 * (inline_bytes - shared_bytes) / inline_bytes:.1f}%), "
            f"{inline_copies - shared_copies} copies"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
