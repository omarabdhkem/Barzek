#!/usr/bin/env python3
"""Run the Rust differential fixtures on an independent aarch64 oracle.

The translation-core test `dump_fixtures_for_oracle_harness` writes one JSON
record per fixture case: body words, six arguments, mapped guest memory, and
the expected X0. This script builds a static aarch64 ELF per case, runs it
under qemu-aarch64-static, and compares X0.

Placement rules:
  * guest memory goes into writable sections pinned at the fixture addresses,
    so the body sees the same bytes the interpreter does;
  * the body is linked at GUEST_ADDRESS so PC-relative page arithmetic (ADRP)
    means the same thing on both sides. If a memory region occupies that page,
    the body moves to 0x800000 and the case is reported as not comparable.

A disagreement is a finding, never something to retry. A case that reads a
system register is reported separately: its value belongs to the oracle.

Requires clang with an aarch64 target, lld and qemu-aarch64-static (7.2.2).
"""

import json
import os
import subprocess
import sys

QEMU = os.environ.get("QEMU_AARCH64", "qemu-aarch64-static")
WORK = os.environ.get("ORACLE_WORK", "/tmp/oracle")
GUEST_ADDRESS = 0x1000
RELOCATED_ADDRESS = 0x800000
REG_BLOCK = 31 * 8
FRAME = 512


def load_imm(reg, value):
    value &= (1 << 64) - 1
    parts = [(value >> (16 * i)) & 0xFFFF for i in range(4)]
    out = []
    placed = False
    for index, part in enumerate(parts):
        if not placed:
            if part or index == 3:
                shift = "" if index == 0 else ", lsl #%d" % (16 * index)
                out.append("  movz x%d, #0x%x%s" % (reg, part, shift))
                placed = True
        elif part:
            out.append("  movk x%d, #0x%x, lsl #%d" % (reg, part, 16 * index))
    if not placed:
        out.append("  movz x%d, #0" % reg)
    return out


def word_value(word):
    return int(word, 16)


def reads_system_register(words):
    return any((word_value(w) & 0xFFF00000) == 0xD5300000 for w in words)


def is_pc_relative(words):
    return any((word_value(w) & 0x9F000000) == 0x90000000 for w in words)


def body_words(case):
    body = list(case["words"])
    if body and word_value(body[-1]) in (0xD65F03C0, 0xD65F0BFF):
        body = body[:-1]
    return body


def plan(case):
    """Decide where the body lives and whether the case is comparable."""
    body = body_words(case)
    size = (len(body) + 4) * 4
    relocated = False
    for region in case.get("memory") or []:
        start = region["base"]
        end = start + len(region["hex"]) // 2
        if start < GUEST_ADDRESS + size and end > GUEST_ADDRESS:
            relocated = True
    code_base = RELOCATED_ADDRESS if relocated else GUEST_ADDRESS
    comparable = not (relocated and is_pc_relative(body))
    return body, code_base, comparable


def build_source(case, body, code_base):
    lines = [".text", ".global _start", "_start:"]
    lines.append("  sub sp, sp, #%d" % FRAME)
    for index, argument in enumerate(case["arguments"]):
        lines += load_imm(index, argument)
    lines.append("  bl body_entry")
    for index in range(31):
        lines.append("  str x%d, [sp, #%d]" % (index, 256 + index * 8))
    lines += [
        "  add x1, sp, #256",
        "  mov x0, #1",
        "  mov x2, #%d" % REG_BLOCK,
        "  mov x8, #64",
        "  svc #0",
        "  mov x0, #0",
        "  mov x8, #93",
        "  svc #0",
        '.section .body, "ax"',
        "body_entry:",
    ]
    for word in body:
        lines.append("  .inst %s" % word)
    lines.append("  ret")
    for index, region in enumerate([r for r in (case.get("memory") or []) if r["base"] < 0x7FF000000000]):
        data = bytes.fromhex(region["hex"])
        lines.append('.section .mem%d, "aw"' % index)
        for offset in range(0, len(data), 16):
            lines.append("  .byte " + ", ".join(str(byte) for byte in data[offset:offset + 16]))
    return "\n".join(lines) + "\n"


def run_case(index, case, body, code_base):
    os.makedirs(WORK, exist_ok=True)
    source = os.path.join(WORK, "case%03d.s" % index)
    binary = os.path.join(WORK, "case%03d.elf" % index)
    with open(source, "w") as handle:
        handle.write(build_source(case, body, code_base))
    script = os.path.join(WORK, "case%03d.ld" % index)
    places = [(code_base, ".body"), (0x400000, ".text")]
    for region_index, region in enumerate([r for r in (case.get("memory") or []) if r["base"] < 0x7FF000000000]):
        places.append((region["base"], ".mem%d" % region_index))
    places.sort()
    text = ["ENTRY(_start)", "PHDRS", "{"]
    for position, (address, name) in enumerate(places):
        text.append("  seg%d PT_LOAD FLAGS(%d);" % (position, 6 if name.startswith(".mem") else 5))
    text += ["}", "SECTIONS", "{"]
    for position, (address, name) in enumerate(places):
        text.append("  %s 0x%x : { *(%s) } :seg%d" % (name, address, name, position))
    text.append("}")
    with open(script, "w") as handle:
        handle.write("\n".join(text) + "\n")
    command = ["clang", "--target=aarch64-linux-gnu", "-nostdlib", "-static",
               "-fuse-ld=lld", "-Wl,--build-id=none", "-Wl,-T," + script,
               "-o", binary, source]
    subprocess.run(command, check=True, capture_output=True)
    result = subprocess.run([QEMU, binary], capture_output=True, timeout=60)
    if len(result.stdout) < REG_BLOCK:
        return None, "no register block (exit %d): %s" % (
            result.returncode, result.stderr.decode("utf-8", "replace")[:160])
    return [int.from_bytes(result.stdout[i:i + 8], "little")
            for i in range(0, REG_BLOCK, 8)], None


def main():
    path = sys.argv[1] if len(sys.argv) > 1 else "/tmp/fx.json"
    cases = json.load(open(path))
    picks = {int(value) for value in sys.argv[2:]}
    ran = 0
    findings = []
    informational = []
    uncomparable = []
    for index, case in enumerate(cases):
        if picks and index not in picks:
            continue
        label = "%s / %s" % (case["fixture"], case["label"])
        body, code_base, comparable = plan(case)
        try:
            registers, error = run_case(index, case, body, code_base)
        except (subprocess.CalledProcessError, ValueError) as failure:
            detail = getattr(failure, "stderr", b"") or str(failure).encode()
            findings.append((label, "build failed: %s" % detail.decode("utf-8", "replace")[:200]))
            continue
        except subprocess.TimeoutExpired:
            findings.append((label, "timed out under %s" % QEMU))
            continue
        if error:
            findings.append((label, error))
            continue
        ran += 1
        expected = case["expected"]
        if registers[0] == expected:
            continue
        detail = "x0 = 0x%016x, expected 0x%016x" % (registers[0], expected)
        if not comparable:
            uncomparable.append((label, detail))
        elif reads_system_register(body):
            informational.append((label, detail))
        else:
            findings.append((label, detail))
    print("%d cases run, %d findings, %d oracle-value, %d not comparable" % (
        ran, len(findings), len(informational), len(uncomparable)))
    for label, detail in findings:
        print("FINDING %s: %s" % (label, detail))
    for label, detail in informational:
        print("ORACLE-VALUE %s: %s" % (label, detail))
    for label, detail in uncomparable:
        print("NOT-COMPARABLE %s: %s" % (label, detail))
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
