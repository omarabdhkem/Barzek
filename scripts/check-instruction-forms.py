#!/usr/bin/env python3
"""Check every row of the faulting-PC form table against capstone.

The histogram in `run-share-corpus.py` prints nothing but the labels in that table, so
a wrong row is a wrong result with no way to notice it. Two rows were wrong until this
check existed: 0xA9400000 was labelled an unsigned offset, which LDP does not have, and
0xAD400000 was labelled the integer pair load when it is the SIMD&FP pair with Q
registers. A third, the `sub (immediate)` mask, matched nothing at all and would have
shown up only as encodings the table called unrecognised.

So: one known word per row, disassembled by capstone, and the mnemonic capstone reports
must be the mnemonic the row's label starts with. Every row needs a word, and every word
needs a row - a missing word is a row nobody checked, and a word no row claims is a row
whose mask is wrong.

Usage: scripts/check-instruction-forms.py [--module PATH]
Exit status is 1 when a row's label disagrees with capstone, when a row has no word, or
when a word is claimed by no row.
"""

from __future__ import annotations

import argparse
import importlib.util
import sys
from pathlib import Path

try:
    from capstone import CS_ARCH_ARM64, CS_MODE_ARM, Cs
except ImportError:
    print("capstone is not installed: pip install capstone", file=sys.stderr)
    sys.exit(1)

ROOT = Path(__file__).resolve().parent.parent


def load_engine(path):
    spec = importlib.util.spec_from_file_location("run_share_corpus", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--module", default=str(ROOT / "scripts" / "run-share-corpus.py"),
                        help="the file holding FORMS and FORM_WORDS; the run-share script "
                             "by default, and a broken copy when this check is itself tested")
    args = parser.parse_args()
    module = load_engine(args.module)
    forms = {label: (mask, value) for mask, value, label in module.FORMS}
    words = module.FORM_WORDS
    disassembler = Cs(CS_ARCH_ARM64, CS_MODE_ARM)

    failures = 0
    for label, (mask, value) in forms.items():
        word = words.get(label)
        if word is None:
            failures += 1
            print(f"FAIL {label!r}: no known word, so this row has never been checked")
            continue
        if word & mask != value:
            failures += 1
            print(f"FAIL {label!r}: 0x{word:08x} does not match the row's mask "
                  f"0x{mask:08x}/0x{value:08x}, so the row can never be selected")
            continue
        instruction = next(disassembler.disasm(word.to_bytes(4, "little"), 0x1000), None)
        if instruction is None:
            failures += 1
            print(f"FAIL {label!r}: capstone does not decode 0x{word:08x}")
            continue
        wanted = label.split()[0]
        if instruction.mnemonic != wanted:
            failures += 1
            print(f"FAIL {label!r}: capstone reads 0x{word:08x} as "
                  f"{instruction.mnemonic} {instruction.op_str!r}, not {wanted!r}")
            continue
        if module.instruction_form(word) != label:
            failures += 1
            print(f"FAIL {label!r}: the table reads 0x{word:08x} as "
                  f"{module.instruction_form(word)!r}")
            continue
        print(f"PASS {label}: 0x{word:08x} is {instruction.mnemonic} {instruction.op_str}")

    unclaimed = [label for label in words if label not in forms]
    for label in unclaimed:
        failures += 1
        print(f"FAIL {label!r}: a known word for a row the table does not have")

    if failures:
        print(f"{failures} row(s) disagree with capstone", file=sys.stderr)
        return 1
    print(f"instruction forms: {len(forms)} rows, every label agrees with capstone")
    return 0


if __name__ == "__main__":
    sys.exit(main())
