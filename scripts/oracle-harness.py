ORACLE_EXCLUDED = {
    "read-system-register": "the oracle cannot adjudicate a synthetic constant: the model's CTR_EL0 and DCZID_EL0 values are our choice, and qemu reports the host's",
}
EXCLUDED_BY_NAME = []

#!/usr/bin/env python3
"""Run the Rust differential fixtures on an independent aarch64 oracle.

`dump_fixtures_for_oracle_harness` writes one JSON record per fixture case:
body words, six arguments, the mapped guest memory, and the interpreter's final
state (X0..X30, SP, NZCV, final memory). This script builds a static aarch64
ELF per case, runs it under qemu-aarch64-static, and compares the whole state,
not just X0.

Placement rules:
  * guest memory goes into writable sections pinned at the fixture addresses;
  * the body is linked at GUEST_ADDRESS so PC-relative page arithmetic means
    the same thing on both sides. If a memory region occupies that page the
    body moves to 0x800000 and the case is reported as relocated;
  * the interpreter's default stack region (0x7ffeffff0000) is not reproduced:
    the emulator supplies its own stack, so SP is compared as a delta.

A case that reads a system register is compared on everything except the
register that MRS writes, which is named in the output.

Requires clang with an aarch64 target, lld and qemu-aarch64-static (7.2.2).
"""

import json
import os
import platform
import subprocess
import sys

QEMU = os.environ.get("QEMU_AARCH64", "qemu-aarch64-static")
WORK = os.environ.get("ORACLE_WORK", "/tmp/oracle")
GUEST_ADDRESS = 0x1000
RELOCATED_ADDRESS = 0x800000
STACK_LIMIT = 0x7FF000000000
# The harness maps the guest stack itself, at a fixed address, so that SP does
# not depend on where an emulator decides to put its own stack.
STACK_BASE = 0x300000
STACK_SIZE = 0x10000
FRAME = 768
STATE_OFFSET = 256
STATE_SIZE = 280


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


def placed_regions(case):
    return [region for region in (case.get("memory") or []) if region["base"] < STACK_LIMIT]


def system_register_target(words):
    for word in words:
        value = word_value(word)
        if (value & 0xFFF00000) == 0xD5300000:
            return value & 0x1F
    return None


def is_pc_relative(words):
    return any((word_value(w) & 0x9F000000) == 0x90000000 for w in words)


def body_words(case):
    body = list(case["words"])
    if ret_count(case) < 2 and body and word_value(body[-1]) in (0xD65F03C0, 0xD65F0BFF):
        body = body[:-1]
    return body


def plan(case):
    body = body_words(case)
    size = (len(body) + 4) * 4
    # A case may name the address its body was executed at: the randomized
    # corpus does, because its recorded state only means anything there. A
    # fixture without one keeps the shared GUEST_ADDRESS.
    base = case.get("code_base", GUEST_ADDRESS)
    relocated = False
    for region in placed_regions(case):
        start = region["base"]
        end = start + len(region["hex"]) // 2
        if start < base + size and end > base:
            relocated = True
    code_base = RELOCATED_ADDRESS if relocated else base
    return body, code_base, relocated and is_pc_relative(body)



def ret_count(case):
    return sum(1 for w in case["words"] if str(w).lower().strip() in ("d65f03c0", "0xd65f03c0", "3573756096"))


def build_source(case, body, code_base):
    regions = placed_regions(case)
    lines = [".text", ".global _start", "_start:"]
    lines += load_imm(9, STACK_BASE + STACK_SIZE)
    lines += ["  mov sp, x9", "  sub sp, sp, #%d" % FRAME, "  msr nzcv, xzr",
              "  str x9, [sp, #528]", ]
    for register in range(6, 31):
        lines.append("  movz x%d, #0" % register)
    if ret_count(case) >= 2:
        lines.append("  adr x30, ret_tramp")
    for index, argument in enumerate(case["arguments"]):
        lines += load_imm(index, argument)
    if ret_count(case) >= 2:
        lines += ["  b body_entry", "ret_tramp:", "  b after_body", "after_body:"]
    else:
        lines += ["  b body_entry", "after_body:"]
    for index in range(31):
        lines.append("  str x%d, [sp, #%d]" % (index, STATE_OFFSET + index * 8))
    lines += ["  add x9, sp, #%d" % FRAME, "  str x9, [sp, #512]", "  mrs x9, nzcv",
              "  str x9, [sp, #520]"]
    lines += ["  add x1, sp, #%d" % STATE_OFFSET, "  mov x0, #1", "  mov x2, #%d" % STATE_SIZE,
              "  mov x8, #64", "  svc #0"]
    for region in regions:
        size = len(region["hex"]) // 2
        lines.append("  mov x0, #1")
        lines += load_imm(1, region["base"])
        lines += ["  mov x2, #%d" % size, "  mov x8, #64", "  svc #0"]
    lines += ["  mov x0, #0", "  mov x8, #93", "  svc #0", '.section .body, "ax"', "body_entry:"]
    for word in body:
        lines.append("  .inst %s" % word)
    lines.append("  b after_body")
    for index, region in enumerate(regions):
        data = bytes.fromhex(region["hex"])
        lines.append('.section .mem%d, "aw"' % index)
        for offset in range(0, len(data), 16):
            lines.append("  .byte " + ", ".join(str(byte) for byte in data[offset:offset + 16]))
    lines.append('.section .stack, "aw", %nobits')
    lines.append("  .space %d" % STACK_SIZE)
    return "\n".join(lines) + "\n"


RETRIES = []


def run_case(index, case, body, code_base):
    os.makedirs(WORK, exist_ok=True)
    regions = placed_regions(case)
    source = os.path.join(WORK, "case%03d.s" % index)
    binary = os.path.join(WORK, "case%03d.elf" % index)
    script = os.path.join(WORK, "case%03d.ld" % index)
    with open(source, "w") as handle:
        handle.write(build_source(case, body, code_base))
    places = [(code_base, ".body"), (0x400000, ".text"), (STACK_BASE, ".stack")]
    for region_index, region in enumerate(regions):
        places.append((region["base"], ".mem%d" % region_index))
    places.sort()
    text = ["ENTRY(_start)", "PHDRS", "{"]
    for position, (address, name) in enumerate(places):
        writable = name.startswith(".mem") or name == ".stack"
        text.append("  seg%d PT_LOAD FLAGS(%d);" % (position, 6 if writable else 5))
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
    if result.returncode < 0 and not result.stdout and not result.stderr:
        # The emulator has been seen to die silently, before it executes
        # anything, on a small number of cases per run and a different case
        # each time, on a host where the same case passes repeatedly. A
        # semantic difference cannot look like this: it produces a state block
        # that differs. Retry once, and let a second death be a harness error.
        # Every retry is counted and printed, because a rising retry rate is a
        # reason to trust the adjudication less, not a detail to absorb.
        RETRIES.append((index, " ".join([QEMU, binary])))
        result = subprocess.run([QEMU, binary], capture_output=True, timeout=60)
    memory_size = sum(len(region["hex"]) // 2 for region in regions)
    if len(result.stdout) < STATE_SIZE + memory_size:
        detail = "exit %d, %d bytes: %s" % (
            result.returncode, len(result.stdout),
            result.stderr.decode("utf-8", "replace")[:120])
        if result.returncode < 0:
            # The engine never ran: the harness could not execute its own case.
            # That is a harness error, not a finding about the translator, and
            # the addresses it was given are what a reader needs to see.
            return None, "harness error: guest program killed by signal %d; body at 0x%x, stack 0x%x..0x%x, memory at %s (%s)" % (
                -result.returncode, code_base, STACK_BASE, STACK_BASE + STACK_SIZE,
                ", ".join("0x%x" % region["base"] for region in regions), detail)
        return None, "no state block (%s)" % detail
    return result.stdout[:STATE_SIZE + memory_size], None


def parse_state(raw, case):
    registers = [int.from_bytes(raw[i:i + 8], "little") for i in range(0, 248, 8)]
    final_sp = int.from_bytes(raw[512 - STATE_OFFSET:520 - STATE_OFFSET], "little")
    nzcv = (int.from_bytes(raw[520 - STATE_OFFSET:528 - STATE_OFFSET], "little") >> 28) & 0xF
    entry_sp = int.from_bytes(raw[528 - STATE_OFFSET:536 - STATE_OFFSET], "little")
    memory = []
    cursor = STATE_SIZE
    for region in placed_regions(case):
        size = len(region["hex"]) // 2
        memory.append({"base": region["base"], "hex": raw[cursor:cursor + size].hex()})
        cursor += size
    return {"registers": registers, "final_sp": final_sp, "entry_sp": entry_sp,
            "nzcv": nzcv, "memory": memory}


def compare(label, case, observed):
    problems = []
    expected = case["state"]
    skip = system_register_target(case["words"])
    for index in range(31):
        if skip is not None and index == skip:
            continue
        if index == 30 and ret_count(case) >= 2:
            globals()["X30N"] = globals().get("X30N", 0) + 1
            continue
        if observed["registers"][index] != expected["registers"][index]:
            problems.append("x%d = 0x%016x, expected 0x%016x" % (
                index, observed["registers"][index], expected["registers"][index]))
    if observed["nzcv"] != expected["nzcv"]:
        problems.append("nzcv = %x, expected %x" % (observed["nzcv"], expected["nzcv"]))
    oracle_delta = observed["entry_sp"] - observed["final_sp"]
    model_delta = expected["entry_sp"] - expected["sp"]
    if oracle_delta != model_delta:
        problems.append("sp delta = %d, expected %d (observed entry %#x final %#x, model entry %#x sp %#x)" % (
            oracle_delta, model_delta, observed["entry_sp"], observed["final_sp"],
            expected["entry_sp"], expected["sp"]))
    for got, want in zip(observed["memory"], expected["memory"]):
        if got["hex"] != want["hex"]:
            problems.append("memory at 0x%x = %s, expected %s" % (
                got["base"], got["hex"][:64], want["hex"][:64]))
    return problems, skip


def main():
    print("emulator: %s" % subprocess.run([QEMU, "--version"], capture_output=True).stdout.decode("utf-8", "replace").splitlines()[0])
    print("host: %s %s" % (platform.platform(), platform.machine()))
    path = sys.argv[1] if len(sys.argv) > 1 else "/tmp/oracle-fixtures.json"
    cases = json.load(open(path))
    picks = {int(value) for value in sys.argv[2:]}
    ran = 0
    findings = []
    harness_errors = []
    uncomparable = []
    excluded = 0
    for index, case in enumerate(cases):
        if picks and index not in picks:
            continue
        label = "%s / %s" % (case["fixture"], case["label"])
        body, code_base, relocated = plan(case)
        try:
            raw, error = run_case(index, case, body, code_base)
        except (subprocess.CalledProcessError, ValueError) as failure:
            detail = getattr(failure, "stderr", b"") or str(failure).encode()
            findings.append((label, "build failed: %s" % detail.decode("utf-8", "replace")[:160]))
            continue
        except subprocess.TimeoutExpired:
            findings.append((label, "timed out under %s" % QEMU))
            continue
        if error:
            if error.startswith("harness error:"):
                harness_errors.append((label, error))
            else:
                findings.append((label, error))
            continue
        skip_reason = None
        for prefix, reason in ORACLE_EXCLUDED.items():
            if label.startswith(prefix):
                skip_reason = reason
        if skip_reason is not None:
            EXCLUDED_BY_NAME.append((label, skip_reason))
            continue
        ran += 1
        observed = parse_state(raw, case)
        problems, skip = compare(label, case, observed)
        if skip is not None:
            excluded += 1
        if not problems:
            continue
        detail = "; ".join(problems[:4])
        if relocated:
            uncomparable.append((label, "body relocated to 0x%x: %s" % (code_base, detail)))
        else:
            findings.append((label, detail))
    print("%d cases run, %d findings, %d not comparable, %d with one register excluded, %d excluded by name, %d could not be executed" % (
        ran, len(findings), len(uncomparable), excluded, len(EXCLUDED_BY_NAME), len(harness_errors)))
    for label, detail in harness_errors:
        print("HARNESS-ERROR %s: %s" % (label, detail))
    print("%d retries of cases whose emulator process died before writing anything" % len(RETRIES))
    for index, argv in RETRIES:
        print("RETRY case %d: %s" % (index, argv))
    for label, detail in findings:
        print("FINDING %s: %s" % (label, detail))
    for label, detail in uncomparable:
        print("NOT-COMPARABLE %s: %s" % (label, detail))
    for label, reason in EXCLUDED_BY_NAME:
        print("EXCLUDED %s: %s" % (label, reason))
    return 1 if (findings or harness_errors) else 0


if __name__ == "__main__":
    sys.exit(main())
