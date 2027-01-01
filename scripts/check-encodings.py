#!/usr/bin/env python3
"""Round-trip the differential fixtures through llvm-mc.

Every instruction word in a fixture body is hand-typed, and each one carries a
comment naming the instruction it is supposed to be. A constant that disagrees
with its comment is invisible to the test suite: the interpreter and the
translator both decode whatever constant they are handed, so they agree with
each other and with a wrong fixture. This check compares the constant against
llvm-mc instead.

For every word inside a `code: &[ ... ]` fixture body it requires:

  1. the constant disassembles to a real instruction, not `.word`;
  2. that disassembly assembles back to the same constant;
  3. the fixture comment, when it is an instruction rather than prose,
     assembles to the same constant.

Words passed to `decode(...)` in the unit tests get steps 1 and 2 only: a
constant that is not a valid instruction there is reported as a skip, because
some tests deliberately feed words the decoder must reject.

Usage: `make fixtures-check`, or `python3 scripts/check-encodings.py`. Needs
`llvm-mc` on PATH (LLVM 15 or newer). CI runs it in the `Encoding oracle` job
(`.github/workflows/encodings.yml`), which installs and pins LLVM 18, so this
is not a local-only check.
"""

from __future__ import annotations

import re
import subprocess
import shutil
import sys

FIXTURES = "crates/translation-core/tests/differential.rs"
UNIT_TESTS = "crates/translation-core/src/arm64.rs"

WORD = re.compile(r"0x([0-9a-fA-F][0-9a-fA-F_]*)")
COMMENT = re.compile(r"//\s*(.+?)\s*$")
ENCODING = re.compile(r"// encoding: \[([^\]]+)\]")


def require_llvm_mc() -> None:
    """Refuse, naming the tool, when llvm-mc cannot be run at all.

    Without it every fixture word would be reported as "not an A64
    instruction", which is a wrong answer about the fixtures rather than a
    statement about this machine. A check that cannot run must say so.
    """
    if shutil.which("llvm-mc") is None:
        print(
            "check-encodings: llvm-mc is not on PATH, so no fixture word was "
            "compared. Install LLVM 15 or newer (CI pins LLVM 18 in the "
            "Encoding oracle job), or run this where llvm-mc exists.",
            file=sys.stderr,
        )
        raise SystemExit(1)


def llvm_mc(args: list[str], text: str) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(
            ["llvm-mc", "-triple=aarch64", *args],
            input=text,
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError as error:
        print(
            f"check-encodings: cannot run llvm-mc ({error}). Nothing was "
            "compared; this is a missing tool, not a fixture defect.",
            file=sys.stderr,
        )
        raise SystemExit(1)


def assemble(mnemonic: str) -> bytes | None:
    """Bytes llvm-mc encodes for one instruction, or None if it rejects it."""
    result = llvm_mc(["-show-encoding"], mnemonic + "\n")
    if result.returncode != 0:
        return None
    match = ENCODING.search(result.stdout)
    if match is None:
        return None
    return bytes(int(byte, 16) for byte in match.group(1).split(","))


def disassemble(word: int) -> str | None:
    """The instruction llvm-mc reads from a word, or None if it is not one."""
    text = " ".join("0x%02x" % byte for byte in word.to_bytes(4, "little")) + "\n"
    result = llvm_mc(["-disassemble"], text)
    if result.returncode != 0:
        return None
    lines = [
        line.strip()
        for line in result.stdout.splitlines()
        if line.strip() and line.strip() != ".text"
    ]
    if not lines:
        return None
    if lines[0].startswith(".word") or lines[0].startswith(".inst"):
        return None
    return lines[0]


def strip_prose(comment: str) -> str:
    """Drop a trailing parenthetical or gloss the comment may carry."""
    comment = comment.split(" (")[0]
    return comment.strip().rstrip(".")


def fixture_words(path: str) -> list[tuple[int, int, int, str]]:
    """(line number, word, offset in body, comment) for every fixture body word."""
    found = []
    in_code = False
    offset = 0
    with open(path, encoding="utf-8") as handle:
        for number, line in enumerate(handle, start=1):
            stripped = line.strip()
            if stripped == "code: &[":
                in_code = True
                offset = 0
                continue
            if in_code and stripped == "],":
                in_code = False
                continue
            if not in_code:
                continue
            match = WORD.search(line)
            if match is None:
                continue
            comment = COMMENT.search(line)
            found.append(
                (
                    number,
                    int(match.group(1).replace("_", ""), 16),
                    offset,
                    comment.group(1) if comment else "",
                )
            )
            offset += 4
    return found


CONST_ARRAY = re.compile(r"^const (\w+): &\[u32\] = &\[$")


def const_array_words(path: str) -> list[tuple[str, int, int, str]]:
    """(array, line number, word, comment) for every top-level fixture array word.

    The differential tests take their bodies from `const NAME: &[u32] = &[...]`
    arrays at the top of the file, and `fixture_words` above never read them: it
    only looks between `code: &[` and `],`. That left 133 instruction words with
    instruction comments outside the check, which is how `0xd503_20ff` carried a
    `wfi` comment while encoding `xpaclri`. These are the same three
    requirements, on the other half of the file.
    """
    found = []
    current: str | None = None
    with open(path, encoding="utf-8") as handle:
        for number, line in enumerate(handle, start=1):
            match = CONST_ARRAY.match(line)
            if match is not None:
                current = match.group(1)
                continue
            if current is not None and line.strip() == "];":
                current = None
                continue
            if current is None:
                continue
            word = WORD.search(line)
            if word is None:
                continue
            comment = COMMENT.search(line)
            found.append(
                (
                    current,
                    number,
                    int(word.group(1).replace("_", ""), 16),
                    comment.group(1) if comment else "",
                )
            )
    return found


def decode_words(path: str) -> list[tuple[int, int]]:
    """(line number, word) for every constant passed to decode(...)."""
    found = []
    with open(path, encoding="utf-8") as handle:
        for number, line in enumerate(handle, start=1):
            for match in re.finditer(r"decode\((0x[0-9a-fA-F_]+)", line):
                found.append((number, int(match.group(1).replace("_", ""), 16)))
    return found


def main() -> int:
    require_llvm_mc()
    failures = 0
    unverified = 0
    total = 0

    for number, word, offset, comment in fixture_words(FIXTURES):
        total += 1
        where = f"{FIXTURES}:{number}"
        instruction = disassemble(word)
        if instruction is None:
            print(f"FAIL {where}: 0x{word:08x} is not an A64 instruction")
            failures += 1
            continue
        round_trip = assemble(instruction)
        if round_trip != word.to_bytes(4, "little"):
            print(
                f"FAIL {where}: 0x{word:08x} disassembles to {instruction!r}, "
                f"which assembles to {round_trip.hex() if round_trip else 'nothing'}"
            )
            failures += 1
            continue
        if not comment:
            continue
        claim = assemble(strip_prose(comment))
        if claim is None:
            unverified += 1
            print(f"skip {where}: comment is not an instruction: {comment!r}")
            continue
        if claim != word.to_bytes(4, "little"):
            print(
                f"FAIL {where}: comment {comment!r} assembles to {claim.hex()}, "
                f"but the fixture uses 0x{word:08x}"
            )
            failures += 1

    for array, number, word, comment in const_array_words(FIXTURES):
        total += 1
        where = f"{FIXTURES}:{number} ({array})"
        instruction = disassemble(word)
        if instruction is None:
            print(f"FAIL {where}: 0x{word:08x} is not an A64 instruction")
            failures += 1
            continue
        round_trip = assemble(instruction)
        if round_trip != word.to_bytes(4, "little"):
            print(
                f"FAIL {where}: 0x{word:08x} disassembles to {instruction!r}, "
                f"which assembles to {round_trip.hex() if round_trip else 'nothing'}"
            )
            failures += 1
            continue
        if not comment:
            continue
        claim = assemble(strip_prose(comment))
        if claim is None:
            unverified += 1
            print(f"skip {where}: comment is not an instruction: {comment!r}")
            continue
        if claim != word.to_bytes(4, "little"):
            print(
                f"FAIL {where}: comment {comment!r} assembles to {claim.hex()}, "
                f"but the fixture uses 0x{word:08x}"
            )
            failures += 1

    for number, word in decode_words(UNIT_TESTS):
        instruction = disassemble(word)
        if instruction is None:
            unverified += 1
            continue
        total += 1
        round_trip = assemble(instruction)
        if round_trip != word.to_bytes(4, "little"):
            print(
                f"FAIL {UNIT_TESTS}:{number}: 0x{word:08x} disassembles to "
                f"{instruction!r}, which does not assemble back to it"
            )
            failures += 1

    verified = total - unverified - failures
    print(
        f"{verified} verified of {total} words, {unverified} unverified, {failures} failed"
    )
    print(
        "a word is verified only when its comment assembles to the same bytes it is"
        " coded as; unverified words are counted in the total and never as verified"
    )
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
