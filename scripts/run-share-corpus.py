#!/usr/bin/env python3
"""Run the pinned corpus through the run-share harness and publish one share.

`crates/proxy-bridge/examples/run_share.rs` measures one library and prints what
it found. This driver is what turns that into the corpus number the milestone
criterion asks for: every library in the pinned corpus, entered with the same
fixed input set, compared against `qemu-aarch64` through
`scripts/run-share-oracle.py`, with the corpus identity and the commit printed
beside the share.

It is a driver and not a second instrument. It parses the harness's own output
and never recomputes a bucket from anything else, so the two cannot disagree
about what "matched" means without the parse failing.

Three things make it fail rather than print:

  1. the control library does not come back matched through this same path, so a
     share of zero cannot be told apart from a harness that never ran anything;
  2. the share is larger than the translate share `docs/COVERAGE.md` reports for
     the head this runs on - a harness that reports more functions running than
     lower is measuring itself, not the engine - and the census figure is read
     from that file at run time rather than carried here as a constant, so the
     two instruments cannot drift apart silently;
  3. the oracle answers nothing for a library at all, which is the absent-oracle
     case the harness itself refuses to measure through.

Every failure prints the reason, the numbers and the file it read, and exits
non-zero. A warning is not enough: a number that contradicts the census has to
stop the run.

Usage:
    run-share-corpus.py --manifest a.manifest --manifest b.manifest \
        --harness target/release/examples/run_share \
        --census docs/COVERAGE.md

The harness binary is passed in rather than built here, so that this script is
the same one whether a developer runs it or CI does, and so that a missing
binary is a named failure instead of a slow surprise.
"""

import argparse
import bisect
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

CONTROL_LIBRARY = "control.so"
CONTROL_EXPORTS = (
    "control_sum_six",
    "control_nested_call",
    "control_memory_copy",
    "control_bit_branches",
    "control_condition_matrix",
)

# One `**1,942 of 9,325 functions lower, 20.8%**` line, and the heading above it
# that names the commit it was measured at.
CENSUS_LINE = re.compile(r"\*\*([\d,]+) of ([\d,]+) functions lower, ([\d.]+)%\*\*")
CENSUS_COMMIT = re.compile(r"measured [^`\n]*`([0-9a-f]{7,40})`")


def fail(code, reason, detail=None):
    print(f"run-share-corpus: FAILED: {reason}", file=sys.stderr)
    if detail:
        for line in detail:
            print(f"  {line}", file=sys.stderr)
    sys.exit(code)


def read_census(path):
    """The newest translate share in the census, with the commit it names."""
    try:
        text = Path(path).read_text(encoding="utf-8")
    except OSError as error:
        fail(3, f"cannot read the census at {path}: {error}")
    lines = text.splitlines()
    for index, line in enumerate(lines):
        match = CENSUS_LINE.search(line)
        if not match:
            continue
        lowered = int(match.group(1).replace(",", ""))
        total = int(match.group(2).replace(",", ""))
        share = float(match.group(3))
        commit = None
        for above in range(index, max(-1, index - 12), -1):
            found = CENSUS_COMMIT.search(lines[above])
            if found:
                commit = found.group(1)
                break
        return {
            "lowered": lowered,
            "total": total,
            "share": share,
            "commit": commit,
            "line": line.strip(),
            "line_number": index + 1,
        }
    fail(3, f"no translate share found in {path}", [
        "the census line looks like '**1,942 of 9,325 functions lower, 20.8%**'",
        "without it there is nothing for the harness share to be checked against",
    ])


def refusal_excerpt(text, limit=10):
    """The fixups behind a loader refusal, first `limit` of them, with the rest counted.

    A refused fixup set is the one message in the harness output whose first line
    says how many follow and whose body is the answer: which soname and which
    symbol could not be bound. The failure report used to keep only the last
    twelve lines of the harness output, and the count is on the first line of the
    block while the list runs to a hundred and forty - so the report said "142
    fixups" and then went quiet. That is the same defect as a soname printed on
    line two: the output knew the answer and the report did not keep it.

    Returns [] when the output has no refused-fixup block.
    """
    lines = text.splitlines()
    for index, line in enumerate(lines):
        if "fixups in this set:" not in line:
            continue
        following = []
        for rest in lines[index + 1:]:
            if not rest.strip() or not rest.startswith("  "):
                break
            following.append(rest.strip())
        if not following:
            return []
        shown = following[:limit]
        if len(following) > limit:
            shown.append("... and %d more" % (len(following) - limit))
        return shown
    return []

def parse_harness(text, depth):
    """Parse one harness run into the buckets the criterion names."""
    header = {}
    for key in ("library", "package", "deb_sha256", "functions in manifest",
                "translator_cache_version", "input set"):
        header[key] = None
    block = None
    current_depth = None
    section = None
    buckets = {}
    reasons = []
    # The oracle refusing to answer is not a loss: those functions never entered
    # the compared population, so their reasons are kept apart from the class
    # lines rather than counted into a table about losses.
    oracle_reasons = []
    oracle_names = []
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("library: "):
            header["library"] = stripped[len("library: "):]
        elif stripped.startswith("package: "):
            header["package"] = stripped[len("package: "):]
        elif stripped.startswith("deb_sha256: "):
            header["deb_sha256"] = stripped[len("deb_sha256: "):]
        elif stripped.startswith("functions in manifest: "):
            header["functions in manifest"] = int(stripped.split(": ")[1])
        elif stripped.startswith("translator_cache_version: "):
            header["translator_cache_version"] = stripped.split(": ")[1]
        elif stripped.startswith("input set: "):
            header["input set"] = stripped[len("input set: "):]
        elif stripped.startswith("depth ") and stripped.endswith(":"):
            current_depth = int(stripped.split()[1].rstrip(":"))
        elif current_depth == depth and section and re.match(r"^\d+\s{2,}\S", stripped):
            # A class line comes first: "  {count}  {reason}", and a reason can
            # contain a colon, so this test has to run before the bucket test or
            # the class is read as a bucket name and dropped.
            count, _, reason = stripped.partition("  ")
            if count.strip().isdigit():
                # The harness appends a producer line to a fault reason so a
                # reader can follow it back to the instruction that wrote the
                # address. It is a diagnosis, not part of the class: it carries a
                # writer's address and an instruction word, so left in it turns
                # one mechanism into one line per function. The coarse kind of
                # producer is inside the class brackets already, and that is the
                # axis the report compares.
                reason = reason.split(" |producer: ")[0].strip()
                entry = (section, int(count.strip()), reason)
                if section.startswith("not addressable"):
                    oracle_reasons.append(entry)
                else:
                    reasons.append(entry)
            continue
        elif (current_depth == depth and section
              and section.startswith("not addressable")
              and stripped.startswith("first: ")):
            # The harness lists one entry per function as "name at 0xADDR: reason",
            # and a reason contains commas, so splitting on every comma turned one
            # function into three fragments and ten into thirty. The entry starts at
            # "name at 0x", and that is the only comma boundary that counts.
            text = stripped[len("first: "):]
            found = list(re.finditer(r"(?:^|, )([^\s,]+) at (0x[0-9a-f]+): ", text))
            for index, match in enumerate(found):
                end = found[index + 1].start() if index + 1 < len(found) else len(text)
                oracle_names.append({
                    "name": match.group(1),
                    "address": match.group(2),
                    "reason": text[match.end():end].rstrip(", "),
                })
            continue
        elif current_depth == depth and ":" in stripped:
            key, _, value = stripped.partition(":")
            key = key.strip()
            value = value.strip()
            if re.fullmatch(r"\d+", value):
                buckets[key] = int(value)
                section = key
            continue
    return header, buckets, reasons, oracle_reasons, oracle_names


# What a fault reason means, in the four classes the milestone is written in.
#
# The harness's memory-fault reasons are pure arithmetic over the regions the
# guest was given, so the mapping is a table rather than a judgement:
#
#   at address 0x0 / below the first page  -> INPUT SET: x2..x7 are zero in the
#       fixed input, so a function that dereferences its second argument faults
#       here because of the shape of the input, not because of the engine.
#   in none of the regions the guest was given -> AMBIGUOUS: it can be a wild
#       pointer from a garbage argument (input set) or a mis-translation (engine),
#       and nothing in the output says which. Resolving it toward the cheap answer
#       is how a class like this stops being a measurement.
#   inside an input region / inside a region the guest was given / inside the
#       thread pointer's page -> AMBIGUOUS, leaning engine: the address was one
#       the guest had, so a fault there is not the input set withholding memory.
#   an svc exception / a callee was refused / a translation refusal -> ENGINE.
#   the oracle gave no answer -> HARNESS.
#
# UNRECOGNISED is the default arm, and it exists because the default arm used to be
# AMBIGUOUS. A bucket that is a judgement and a bucket that is a shrug wore one name,
# and a reason this table has never seen landed in the one that sounds like a decision:
# the report said "ambiguous" about something nobody had looked at. The two are now
# separate classes, and unrecognised carries no judgement at all - it is the table
# saying it does not know the shape of this line, which is a finding about the table
# rather than about the corpus.

# How many class lines the summary shows per library. The step summary truncates
# around 320 lines and the full list is in the harness output, so this is a
# display limit rather than a counting one: the table above is built from every
# line that was parsed.
CLASS_LINES_SHOWN = 10

CLASSES = ("input set", "engine", "no body in the map", "harness", "ambiguous",
           "unrecognised")


def classify(section, reason):
    text = reason.lower()
    if section.startswith("refused"):
        return "engine"
    # A call or branch to an address no region of the code map covers is not an
    # instruction the engine cannot translate and it is not the input set: the
    # body was never offered to it. It gets its own class because the lever it
    # points at is how a unit is built, not what the translator knows, and
    # folding it into engine would price the wrong milestone.
    if "call target" in text or "a callee was refused" in text:
        return "no body in the map"
    if "raised an exception" in text:
        return "engine"
    if "at address 0x0" in text or "below the first page" in text:
        return "input set"
    if "in none of the regions" in text:
        return "ambiguous"
    if "inside an input region" in text or "inside a region the guest was given" in text:
        return "ambiguous"
    if "inside the thread pointer" in text:
        return "ambiguous"
    if "no answer" in text or "cannot find itself" in text or "child did not start" in text:
        return "harness"
    # Not "ambiguous": the default arm is the table admitting it does not recognise
    # this reason, which is a different fact from a reason it reads and cannot
    # resolve. Folding the two together is how a hole in the table hid under a word
    # that sounded like a decision.
    return "unrecognised"


ADDRESS = re.compile(r"\b(at|target|to|address)\s+0x[0-9a-fA-F]+")
OFFSET = re.compile(r"\boffset \d+")
REGISTER = re.compile(r"\b[xw]\d+\b")


def mechanism(reason):
    """The reason with the parts that vary per function taken out.

    A class line carries the address it faulted at, so one mechanism becomes one
    distinct line per address: the corpus printed 4,934 distinct class lines for a
    handful of causes, and a summary that ranks by count shows the same sentence
    ten times with ten addresses. The address is what the line is about and it
    belongs in the record, but it is not what the line means.

    The instruction word is left alone on purpose. "unsupported ARM64 instruction
    0x9b437c43" names an encoding, not a location, and two encodings are two
    findings.
    """
    text = ADDRESS.sub(lambda m: f"{m.group(1)} 0xADDR", reason)
    text = OFFSET.sub("offset N", text)
    text = REGISTER.sub("REG", text)
    return text


# The guest's stack, as the harness lays it out. Both numbers are read from
# crates/translation-core/src/memory.rs (DEFAULT_STACK_SIZE and STACK_TOP) and are
# repeated here rather than imported because this script reads a run, not the crate.
# The stack is mapped [STACK_TOP - STACK_SIZE, STACK_TOP) and the entry SP is
# STACK_TOP, so the first byte above the stack is STACK_TOP itself and an access
# there is outside every region the guest was given.
STACK_TOP = 0x7FFF_0000_0000
STACK_SIZE = 64 * 1024
FAULT_ADDRESS = re.compile(r"at (0x[0-9a-fA-F]+)")


# The instruction forms worth naming, by their fixed bits. A full disassembler is not
# the job here: the question is which form a faulting load or store has, and the top
# bits of an AArch64 encoding answer that without decoding operands.
#
# Every label here is checked against capstone by scripts/check-instruction-forms.py,
# one known word per row, because a table of names with nothing checking it can grow a
# wrong row at any time and the histogram's entire output is those names. Two rows in
# this table were wrong until that check existed: 0xA9400000 was called an unsigned
# offset, which LDP does not have, and 0xAD400000 was called the integer pair load when
# it is the SIMD&FP pair with Q registers.
FORMS = (
    (0xFFC00000, 0xF9400000, "ldr (unsigned offset, 64-bit)"),
    (0xFFC00000, 0xB9400000, "ldr (unsigned offset, 32-bit)"),
    (0xFFC00000, 0x39400000, "ldrb (unsigned offset)"),
    (0xFFC00000, 0x79400000, "ldrh (unsigned offset)"),
    (0xFFC00000, 0xB9800000, "ldrsw (unsigned offset)"),
    (0xFFC00000, 0xF9000000, "str (unsigned offset, 64-bit)"),
    (0xFFC00000, 0xB9000000, "str (unsigned offset, 32-bit)"),
    (0xFFC00000, 0x39000000, "strb (unsigned offset)"),
    (0xFFC00000, 0x79000000, "strh (unsigned offset)"),
    (0xFFE00C00, 0xF8600800, "ldr (register offset)"),
    (0xFFE00C00, 0xF8200800, "str (register offset)"),
    (0xFF000000, 0x58000000, "ldr (literal, 64-bit)"),
    (0xFF000000, 0x18000000, "ldr (literal, 32-bit)"),
    (0xFFC00000, 0x3DC00000, "ldr q (unsigned offset)"),
    (0xFFC00000, 0x3D800000, "str q (unsigned offset)"),
    (0xFFC00000, 0xBD400000, "ldr s (unsigned offset)"),
    (0xFFC00000, 0xFD400000, "ldr d (unsigned offset)"),
    (0xFFC00000, 0xA9400000, "ldp (signed offset, integer)"),
    (0xFFC00000, 0xA9000000, "stp (signed offset, integer)"),
    (0xFFC00000, 0x29400000, "ldp (signed offset, 32-bit)"),
    (0xFFC00000, 0x29000000, "stp (signed offset, 32-bit)"),
    (0xFFC00000, 0xAD400000, "ldp q (signed offset)"),
    (0xFFC00000, 0xAD000000, "stp q (signed offset)"),
    (0xFFC00000, 0x6D400000, "ldp d (signed offset)"),
    (0xFFC00000, 0x2D400000, "ldp s (signed offset)"),
    (0x9F000000, 0x90000000, "adrp"),
    (0x9F000000, 0x10000000, "adr"),
    (0xFF800000, 0x91000000, "add (immediate)"),
    (0xFF800000, 0xD1000000, "sub (immediate)"),
)

# One known word per row, disassembled by the check so a label cannot drift from the
# encoding it names. The words are chosen to be valid instructions, not just to match
# the mask: 0xA9400020 has a zero second register and capstone refuses it.
FORM_WORDS = {
    "ldr (unsigned offset, 64-bit)": 0xF9400420,
    "ldr (unsigned offset, 32-bit)": 0xB9400420,
    "ldrb (unsigned offset)": 0x39400420,
    "ldrh (unsigned offset)": 0x79400420,
    "ldrsw (unsigned offset)": 0xB9800420,
    "str (unsigned offset, 64-bit)": 0xF9000420,
    "str (unsigned offset, 32-bit)": 0xB9000420,
    "strb (unsigned offset)": 0x39000420,
    "strh (unsigned offset)": 0x79000420,
    "ldr (register offset)": 0xF8607820,
    "str (register offset)": 0xF8207820,
    "ldr (literal, 64-bit)": 0x58000020,
    "ldr (literal, 32-bit)": 0x18000020,
    "ldr q (unsigned offset)": 0x3DC00420,
    "str q (unsigned offset)": 0x3D800420,
    "ldr s (unsigned offset)": 0xBD400420,
    "ldr d (unsigned offset)": 0xFD400420,
    "ldp (signed offset, integer)": 0xA9400420,
    "stp (signed offset, integer)": 0xA9000420,
    "ldp (signed offset, 32-bit)": 0x29400420,
    "stp (signed offset, 32-bit)": 0x29000420,
    "ldp q (signed offset)": 0xAD400420,
    "stp q (signed offset)": 0xAD000420,
    "ldp d (signed offset)": 0x6D400420,
    "ldp s (signed offset)": 0x2D400420,
    "adrp": 0x90000000,
    "adr": 0x10000020,
    "add (immediate)": 0x91000020,
    "sub (immediate)": 0xD1000020,
}


def fault_addresses(reason):
    """The address the guest touched and the PC that touched it, from a fault line."""
    found = FAULT_ADDRESS.findall(reason)
    if len(found) >= 2:
        return int(found[0], 16), int(found[1], 16)
    if found:
        return int(found[0], 16), None
    return None, None


def unbased_faults(row):
    """The ambiguous fault lines whose address was a valid vaddr used without the base."""
    span = row.get("span")
    if not span:
        return []
    found = []
    for count, _name, reason in row["reasons"]:
        if classify("fault", reason) != "ambiguous":
            continue
        address, pc = fault_addresses(reason)
        if address is not None and pc is not None and span[0] <= address < span[1]:
            found.append(reason)
    return found


def encoding_histogram(row, reasons):
    """(form -> count, unplaceable, note) for the encoding at each faulting PC.

    The engine records an address and a PC when a guest access faults, and nothing at
    all when one succeeds, so this cannot say whether the same function based some
    other access correctly. It says which form faults, and the note says so rather
    than letting the table imply more than it can.
    """
    image, functions = manifest_functions(row["manifest"])
    if not image or not functions:
        return {}, 0, "the manifest names no image, so no encoding could be read"
    functions.sort()
    starts = [start for start, _size, _offset in functions]
    try:
        image_bytes = Path(image).read_bytes()
    except OSError as error:
        return {}, 0, f"the image could not be read: {error}"
    forms = {}
    outside = 0
    for reason in reasons:
        _address, pc = fault_addresses(reason)
        index = bisect.bisect_right(starts, pc) - 1
        if index < 0:
            outside += 1
            continue
        start, size, offset = functions[index]
        if not (start <= pc < start + max(size, 1)):
            outside += 1
            continue
        at = offset + (pc - start)
        word = image_bytes[at:at + 4]
        name = instruction_form(int.from_bytes(word, "little")) if len(word) == 4 else "past the image"
        forms[name] = forms.get(name, 0) + 1
    return forms, outside, ""


def instruction_form(word):
    """The name of an AArch64 instruction's form, or its encoding when unknown."""
    for mask, value, name in FORMS:
        if word & mask == value:
            return name
    return f"unrecognised 0x{word:08x}"


def library_directory(workdir, collected, manifests):
    """One directory holding every soname this run needs, or None.

    A loader resolves DT_NEEDED from the object's own directory, and a package
    lays its own siblings there: libssl3t64 ships libssl.so.3 and libcrypto.so.3 in
    one root, and a directory holding one and not the other is a directory no real
    system has. So each manifest contributes its own image first, then every
    `*.so*` beside that image, and the workflow's collected directory fills in what
    is still missing.

    First writer wins, deliberately. Two packages can ship the same soname, and a
    directory where libc.so.6 came from whichever root was walked last is worse
    than one where it is absent: the failure would be a wrong libc rather than a
    missing one, and a wrong libc reads as a translation bug.
    """
    if not collected and not manifests:
        return None
    merged = Path(tempfile.mkdtemp(prefix="barzek-libs-", dir=str(workdir)))

    def offer(link: Path, target: Path) -> None:
        if link.exists() or not target.exists():
            return
        link.symlink_to(target.resolve())

    for manifest in manifests:
        image, _rows = manifest_functions(manifest)
        if not image:
            continue
        target = Path(image)
        offer(merged / target.name, target)
        beside = target.parent
        if beside.is_dir():
            for sibling in sorted(beside.iterdir()):
                name = sibling.name
                if ".so" not in name or not sibling.is_file():
                    continue
                offer(merged / name, sibling)

    source = Path(collected) if collected else None
    if source is not None and source.is_dir():
        for entry in sorted(source.iterdir()):
            offer(merged / entry.name, entry)
    return merged


def manifest_functions(path):
    """(address, size, file offset) for every function row in a manifest."""
    rows = []
    image = None
    for line in Path(path).read_text().splitlines():
        fields = line.split("\t")
        if not fields:
            continue
        if fields[0] == "image" and len(fields) > 1:
            image = fields[1]
        if fields[0] == "function" and len(fields) >= 5:
            try:
                rows.append((int(fields[2], 16), int(fields[4], 16), int(fields[3], 16)))
            except ValueError:
                continue
    return image, rows


def manifest_span(path):
    """The object's own address range, from the manifest and its image.

    A faulting address inside this range is a valid virtual address in the wrong
    address space: the image is loaded at a base, and an address that skips the base
    lands exactly here. The manifest names the image, and its PT_LOAD segments give
    the range; when readelf is not available the span of the function rows is used
    instead, which is narrower but still inside the image.
    """
    functions = []
    image = None
    for line in Path(path).read_text().splitlines():
        fields = line.split("\t")
        if not fields:
            continue
        if fields[0] == "image" and len(fields) > 1:
            image = fields[1]
        if fields[0] == "function" and len(fields) >= 5:
            try:
                address = int(fields[2], 16)
                size = int(fields[4], 16)
            except ValueError:
                continue
            functions.append((address, address + max(size, 1)))
    if image:
        try:
            listing = subprocess.run(["readelf", "-lW", image],
                                     capture_output=True, text=True, check=True).stdout
        except (OSError, subprocess.CalledProcessError):
            listing = ""
        spans = []
        for line in listing.splitlines():
            parts = line.split()
            if len(parts) >= 6 and parts[0] == "LOAD":
                try:
                    offset, vaddr, filesz = int(parts[1], 16), int(parts[2], 16), int(parts[4], 16)
                except ValueError:
                    continue
                spans.append((vaddr, vaddr + filesz))
        if spans:
            return min(start for start, _ in spans), max(end for _, end in spans)
    if functions:
        return min(start for start, _ in functions), max(end for _, end in functions)
    return None


def address_band(reason, span=None):
    """Which side of the harness's stack an ambiguous faulting address falls on.

    The ambiguous class is one sentence over hundreds of addresses, and the sentence
    cannot tell a wild pointer from a read of the caller's frame. The address can:
    the harness enters the function with SP at the top of a 64 KiB zeroed stack and
    maps nothing above it, so in AAPCS64 - where the caller's frame and any argument
    past the eighth live at [SP] and above - a function that reads its incoming stack
    arguments reads exactly the address that is not mapped. A fault at or above
    STACK_TOP is that, not the port refusing something it should have mapped.
    """
    found = FAULT_ADDRESS.search(reason)
    if not found:
        return "no address in the line"
    address = int(found.group(1), 16)
    if address >= STACK_TOP:
        return "at or above the stack top: no caller frame above SP"
    if address >= STACK_TOP - STACK_SIZE:
        return "inside the stack range, which should have been mapped"
    if span and span[0] <= address < span[1]:
        return ("inside the object's own address range: a virtual address used "
                "without the image base")
    return "below the stack and outside every region: a wild pointer or an unmapped page"


def grouped_reasons(row):
    """A library's class lines, grouped by mechanism, heaviest first.

    Returns ((class, mechanism), {"count", "addresses", "example"}) pairs. The
    address count is what tells a reader whether a mechanism is one cause seen in
    many places or many causes that happen to share a sentence.
    """
    groups = {}
    for count, name, reason in row["reasons"]:
        key = (name, mechanism(reason))
        entry = groups.setdefault(key, {"count": 0, "addresses": 0, "example": reason})
        entry["count"] += count
        entry["addresses"] += 1
    return sorted(groups.items(), key=lambda item: (-item[1]["count"], item[0]))


def write_classes(path, rows):
    """Write every class line the harness printed, so the summary is not the record.

    The summary shows CLASS_LINES_SHOWN lines per library and the rest exist only in
    the harness output, which the job does not keep. A run whose evidence exists only
    in the part of it that was displayed cannot be examined afterwards: the largest
    bucket in the corpus is 4,934 distinct lines, and fifty of them reach the page.
    This file is that evidence, one line per class line, tab separated.
    """
    lines = ["library\tclass\tcount\tmechanism\treason"]
    for row in rows:
        for count, name, reason in row["reasons"]:
            lines.append("\t".join((row["library"], name, str(count),
                                    mechanism(reason).replace("\t", " "),
                                    reason.replace("\t", " "))))
    Path(path).write_text("\n".join(lines) + "\n")
    return len(lines) - 1


BUCKET_NAMES = {
    "lowered": "lowered",
    "refused": "refused",
    "no body to offer": "no body",
    "entered and returned": "returned",
    "entered and faulted": "faulted",
    "matched qemu": "matched",
    "mismatched qemu": "differed",
    "not addressable by the harness (qemu gave no answer)": "not compared",
}


def harness_output_path(args, manifest):
    """Where this library's raw harness output goes, or None when not keeping it."""
    if not args.harness_out:
        return None
    return Path(args.harness_out) / (Path(manifest).stem + ".txt")


# The phrase run_share.rs prints when a discovery walk stopped at its bound. The
# refusal below greps for it, and a grep for a phrase the harness no longer prints
# matches nothing and passes: an incomplete discovery would read as a clean run,
# silently. So the phrase is checked in the harness source before any output is
# trusted, and a reword turns into a red rather than a quiet regression.
DISCOVERY_STOP_PHRASE = "discovery at the pass limit"

# The line is assembled in run_share.rs - `println!("discovery {stopped}: ...")`
# with `stopped` set to "at the pass limit" - so the phrase the script greps for
# appears in the output and never appears literally in the source. The check
# therefore looks for both pieces: the format prefix and the reason it formats.
DISCOVERY_SOURCE_FRAGMENTS = ('"discovery {stopped}: ', '"at the pass limit"')


def assert_discovery_phrase_is_printed():
    """The harness can still print the phrase this script refuses on."""
    source = (Path(__file__).resolve().parent.parent
              / "crates" / "proxy-bridge" / "examples" / "run_share.rs")
    try:
        text = source.read_text(encoding="utf-8")
    except OSError as error:
        fail(15, f"cannot read the harness source at {source}: {error}", [
            "this check reads the source to prove the refusal below can still match",
        ])
    missing = [fragment for fragment in DISCOVERY_SOURCE_FRAGMENTS if fragment not in text]
    if missing:
        fail(15, f"{source} can no longer print {DISCOVERY_STOP_PHRASE!r}", [
            *(f"missing from the source: {fragment}" for fragment in missing),
            "this script refuses a library whose discovery walk stopped at its bound, and it "
            "finds that by that phrase in the harness output",
            "reworded in one place and not the other, the refusal matches nothing and an "
            "incomplete discovery passes as a clean run",
            "update DISCOVERY_SOURCE_FRAGMENTS and DISCOVERY_STOP_PHRASE here, or restore "
            "the line in run_share.rs",
        ])


# The harness's stderr from the last run. The per-pass discovery record and the
# summary that says whether repeated targets mean a loop or an expansion are
# written to stderr on purpose - the parent reads stdout as the answer, and a
# diagnostic printed there is read as one. They were captured, written into the
# artifact, and never printed, so three runs failed with "a discovery walk stopped
# at its bound" and no record in the log to say why.
LAST_HARNESS_STDERR = ""


def harness_stderr_tail(limit=20):
    """The last lines the harness wrote to stderr, or a line saying there were none."""
    lines = [line for line in LAST_HARNESS_STDERR.splitlines() if line.strip()]
    if not lines:
        return ["the harness wrote nothing to stderr, so this run has no record to read"]
    kept = lines[-limit:]
    return [f"the harness's stderr, last {len(kept)} line(s):", *kept]


def refuse_incomplete_discovery(text, manifest):
    """Refuse a library whose walk stopped at its bound.

    A discovery line saying "at the pass limit" means the walk added some bodies
    and then stopped with the map still incomplete. Whatever the harness answered
    for that function afterwards is an answer from a partial map, and the finding
    is the bound, not the answer. The fixed-point form passes, and a library that
    needed no discovery prints no line at all and passes too - so this refuses the
    one state that means "we did not finish looking", and nothing else.
    """
    stuck = [
        line.strip()
        for line in text.splitlines()
        if line.strip().startswith(DISCOVERY_STOP_PHRASE)
    ]
    if stuck:
        # The per-pass record is written by the child to its stderr, and the parent
        # carries that stderr into the fault reason it prints on stdout - so on this
        # path the record is a stdout line, not a stderr one, and a reader that only
        # looks at stderr reports "nothing to read" about a record it already has.
        # Run 253: 2126 stdout lines, 0 bytes of stderr.
        records = [
            line.strip()
            for line in text.splitlines()
            if line.strip().startswith("discovery-pass")
        ]
        fail(14, f"{manifest}: a discovery walk stopped at its bound, so the map is incomplete", [
            *stuck[:6],
            f"the harness printed {len(text.splitlines())} line(s) to stdout and "
            f"{len(LAST_HARNESS_STDERR)} byte(s) to stderr",
            *(
                [f"the per-pass record, {len(records)} line(s) carried on stdout:"]
                + records[:20]
                if records
                else ["no discovery-pass line reached stdout either"]
            ),
            # Only when the record is not on stdout: saying "wrote nothing to stderr"
            # beside a record that was found there is a line that contradicts the
            # paragraph it sits in.
            *(harness_stderr_tail() if not records else []),
            "a walk that reached DISCOVERY_PASS_LIMIT found some bodies and not the rest",
            "raise the bound in crates/proxy-bridge/examples/run_share.rs only with the "
            "reason it was too small, or fix the walk that keeps finding new targets",
        ])


# A per-library ceiling, so a walk that discovers without converging fails with the
# library's name rather than letting the job's own timeout kill the whole run with
# nothing said. The discovery pass bound is per child; this is the only clock between
# one library and the job clock. Run 266 took 22m48s in total, so 30 minutes is
# headroom rather than a limit anything is expected to touch.
LIBRARY_TIMEOUT_SECONDS = int(os.environ.get("RUN_SHARE_LIBRARY_TIMEOUT_SECONDS", "1800"))


def run_harness(harness, manifest, oracle, depth, limit=None, keep=None, library_dir=None):
    """Run the harness once and return its stdout.

    `keep`, when given, is a path the output is written to before anything is
    parsed. It is written first because the failure that matters most is the one
    that comes after the run: the report refuses a library whose oracle answered
    nothing, and until this file existed the harness output it refused over was
    held in memory and dropped, so a failed run archived an empty artifact and
    the reason it failed was gone with it.
    """
    command = [harness, "--manifest", str(manifest), "--depths", str(depth)]
    if library_dir:
        command += ["--library-dir", str(library_dir)]
    if oracle:
        command += ["--oracle", str(oracle)]
    if limit:
        command += ["--limit", str(limit)]
    try:
        done = subprocess.run(command, capture_output=True, text=True,
                              timeout=LIBRARY_TIMEOUT_SECONDS)
    except subprocess.TimeoutExpired as expired:
        # Keep what the killed run printed before failing, and fail with the library
        # named: the job clock would otherwise end the run with no library, no output
        # and no way to tell a slow library from a stuck one.
        partial = expired.stdout or ""
        if isinstance(partial, bytes):
            partial = partial.decode("utf-8", "replace")
        if keep is not None:
            Path(keep).parent.mkdir(parents=True, exist_ok=True)
            Path(keep).write_text(partial, encoding="utf-8")
        fail(9, f"{manifest}: the harness did not finish within "
                f"{LIBRARY_TIMEOUT_SECONDS} seconds", [
            "the ceiling is per library; RUN_SHARE_LIBRARY_TIMEOUT_SECONDS sets it",
            f"{len(partial.splitlines())} line(s) of output were kept at {keep}",
            "a library that discovers for longer than this is not converging, and the "
            "job's own timeout would have killed the run without naming it",
        ])
    except OSError as error:
        fail(4, f"cannot run the harness at {harness}: {error}")
    global LAST_HARNESS_STDERR
    LAST_HARNESS_STDERR = done.stderr or ""
    if keep is not None:
        Path(keep).parent.mkdir(parents=True, exist_ok=True)
        with open(keep, "w", encoding="utf-8") as handle:
            handle.write(done.stdout)
            if done.stderr:
                handle.write("\n--- stderr ---\n")
                handle.write(done.stderr)
    if done.returncode != 0:
        fail(4, f"the harness exited {done.returncode} for {manifest}", [
            line for line in done.stderr.strip().splitlines()[:6]
        ])
    refuse_incomplete_discovery(done.stdout, manifest)
    return done.stdout


def load_segments(object_path):
    """(file offset, virtual address, file size) for each PT_LOAD, in file order.

    The harness and the oracle both read a function's bytes out of the image at
    the manifest's third field, which is a FILE OFFSET. For an executable whose
    segments are laid out flat, that equals the symbol's address; for a shared
    object it does not, and a manifest written with the address there reads the
    wrong bytes and reports a control that never ran.
    """
    try:
        listing = subprocess.run(
            ["readelf", "-lW", str(object_path)],
            capture_output=True, text=True, check=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError) as error:
        fail(5, f"cannot read the control object's program headers at {object_path}: {error}")
    segments = []
    for line in listing.splitlines():
        fields = line.split()
        if len(fields) >= 6 and fields[0] == "LOAD":
            offset = int(fields[1], 16)
            address = int(fields[2], 16)
            file_size = int(fields[4], 16)
            segments.append((offset, address, file_size))
    if not segments:
        fail(5, f"{object_path} has no PT_LOAD segment, so no function body can be read from it")
    return segments


def file_offset_for(segments, address):
    for offset, start, size in segments:
        if start <= address < start + size:
            return offset + (address - start)
    return None


def control_manifest(object_path, workdir):
    """A manifest for the control object, from its own dynamic symbols."""
    try:
        symbols = subprocess.run(
            ["nm", "-D", "--defined-only", "-S", str(object_path)],
            capture_output=True, text=True, check=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError) as error:
        fail(5, f"cannot read the control object's symbols at {object_path}: {error}")
    segments = load_segments(object_path)
    rows = []
    for line in symbols.splitlines():
        fields = line.split()
        if len(fields) != 4:
            continue
        address, size, kind, name = fields
        if kind not in ("T", "t") or name not in CONTROL_EXPORTS:
            continue
        address = int(address, 16)
        size = int(size, 16)
        offset = file_offset_for(segments, address)
        if offset is None:
            fail(5, f"the control export {name} at 0x{address:x} is in no PT_LOAD segment")
        if size == 0 or size % 4:
            fail(5, f"the control export {name} has size {size}, which is not a whole number of instructions")
        rows.append((name, address, offset, size))
    missing = [name for name in CONTROL_EXPORTS if name not in {row[0] for row in rows}]
    if missing:
        fail(5, f"the control object does not export {', '.join(missing)}")
    path = Path(workdir) / "control.manifest"
    body = [
        "library\tcontrol.so",
        "package\tbuilt by scripts/control-lib/build-control-lib.sh",
        f"image\t{Path(object_path).resolve()}",
    ]
    body += [
        f"function\t{name}\t0x{address:x}\t0x{offset:x}\t0x{size:x}"
        for name, address, offset, size in rows
    ]
    path.write_text("\n".join(body) + "\n", encoding="utf-8")
    return path


def control_rows(manifest):
    """The control manifest's function rows, as (name, address, offset, size)."""
    rows = []
    for line in Path(manifest).read_text(encoding="utf-8").splitlines():
        fields = line.split("\t")
        if len(fields) == 5 and fields[0] == "function":
            rows.append((fields[1], int(fields[2], 16), int(fields[3], 16), int(fields[4], 16)))
    return rows


def run_one(harness, manifest, address, depth, library_dir=None):
    """One export through the harness's own single-function path."""
    try:
        command = [harness, "--manifest", str(manifest), "--one", f"0x{address:x}",
                   "--depth", str(depth)]
        if library_dir:
            command += ["--library-dir", str(library_dir)]
        done = subprocess.run(command, capture_output=True, text=True)
    except OSError as error:
        return f"could not run the harness: {error}"
    # The whole answer, not its first line. A loader refusal puts the count on the
    # header and the names on the lines below it, and the control is the one place a
    # message that says "failed" and nothing else cannot be afforded: the control is
    # what says whether the measurement is trustworthy at all. The excerpt keeps the
    # names and counts the rest; without a refusal block the lines are joined, because
    # any multi-line reason has the same shape.
    text = (done.stdout or done.stderr).strip()
    lines = text.splitlines()
    if not lines:
        return f"no output, exit {done.returncode}"
    excerpt = refusal_excerpt(text, limit=4)
    if excerpt:
        return f"{lines[0]} | " + "; ".join(excerpt)
    return " | ".join(line.strip() for line in lines[:6])


def fault_parity_lock(path, live, run_id):
    """Compare the live fault-parity set against the committed one.

    The set is a property of a run, not of the corpus: the same corpus has read 12,
    11 and 12 again inside an hour, because the reference's death for one function is
    not fixed. So a committed expectation cannot say what the set is - but it can say
    what the set was, and a change to it is then a commit rather than a line in a log
    nobody keeps. The fix for a legitimate change is to commit the new set, which puts
    the change in the diff, dated, with whoever made it on the commit.
    """
    lines = []
    for library, name, address in live:
        lines.append(f"{library}\t{name}\t{address}\tfirst seen {run_id}")
    body = "\n".join(lines) + ("\n" if lines else "")
    header = (
        "# The fault-parity acceptance set: the functions the reference kills in every\n"
        "# one of ten re-runs. One line per member, tab separated:\n"
        "#   <library>\t<name>\t<address>\t<where it was first seen>\n"
        "# A corpus run fails when its live set differs from this file. The fix is to\n"
        "# commit the new set, and the commit message says which member joined or left\n"
        "# and whether the cause was found - the moves are the finding, not the number.\n"
    )
    target = Path(path)
    if not target.exists():
        print()
        print(f"no fault-parity lock at {path}: this run cannot compare its set against one.")
        print("Commit the block below as that file to start the record, and from then on a")
        print("change to the set is a commit rather than a line in a log:")
        print()
        print("-----8<-----")
        print(header + body, end="")
        print("-----8<-----")
        return 0
    committed = {}
    for line in target.read_text().splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        fields = line.split("\t")
        if len(fields) < 3:
            fail(12, f"{path}: a lock line has {len(fields)} fields, not 3", [
                f"line: {line}", "a lock line is <library> <name> <address>, tab separated"])
        committed[(fields[0], fields[1], fields[2])] = line
    live_set = {(library, name, address) for library, name, address in live}
    joined = sorted(live_set - set(committed))
    left = sorted(set(committed) - live_set)
    if joined or left:
        fail(13, "the fault-parity set moved, and the move is the finding", [
            *(f"joined: {library} {name} at {address}" for library, name, address in joined),
            *(f"left:   {library} {name} at {address}" for library, name, address in left),
            f"the committed set is {path}, and this run read {len(live_set)} members",
            "commit the new set in a pull request whose message says which member moved and",
            "whether the cause was found - a set that changes quietly is the finding lost",
        ])
    print()
    print(f"fault parity matches the committed set at {path}: {len(live_set)} members")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--manifest", action="append", default=[],
                        help="one manifest per library, as the harness takes it")
    parser.add_argument("--harness", required=True, help="the built run_share example")
    parser.add_argument("--library-dir", default=None,
                        help="a directory of sonames the child resolves DT_NEEDED against; "
                             "each corpus package extracts to its own root, so without this a "
                             "library cannot find its siblings and the loader refuses the set "
                             "before a single body is offered. It applies to the corpus "
                             "manifests only: the control object is tracked in this repository "
                             "and has no siblings, so it is run against its own directory, and "
                             "passing this to it made the control fail at load before any "
                             "measurement - 'matched 0 of 5 control exports', which is a share "
                             "of nothing")
    parser.add_argument("--oracle", default="scripts/run-share-oracle.py",
                        help="the qemu half; absent means no comparison happens")
    parser.add_argument("--depths", type=int, default=0,
                        help="which depth's block to publish (default 0)")
    parser.add_argument("--census", default="docs/COVERAGE.md",
                        help="where the translate share is read from, at run time")
    parser.add_argument("--control", default="scripts/control-lib/control.so",
                        help="the control object the run must enter first")
    parser.add_argument("--floor", type=float, default=None,
                        help="fail when the corpus share falls below this percentage; the value "
                             "is committed in the workflow, so lowering it is a reviewed change")
    parser.add_argument("--classes-out", default=None,
                        help="write every class line the harness printed to this file, so "
                             "the evidence is kept rather than summarised away")
    parser.add_argument("--lock", default=None,
                        help="the committed fault-parity set; a run fails when the live set "
                             "differs from it, and the fix is to commit the new set")
    parser.add_argument("--harness-out", default=None,
                        help="write each library's raw harness output into this directory, before "
                             "anything is parsed, so a refused run keeps the lines it refused over")
    parser.add_argument("--workdir", default="target/run-share-corpus")
    args = parser.parse_args()

    assert_discovery_phrase_is_printed()

    if not args.manifest:
        fail(2, "no manifests given", [
            "pass --manifest once per library, from scripts/corpus.lock",
            "a corpus share measured over zero libraries is not a measurement",
        ])
    if not Path(args.harness).exists():
        fail(2, f"no harness binary at {args.harness}", [
            "build it first: cargo build --release --example run_share",
        ])
    if not Path(args.oracle).exists():
        fail(2, f"no oracle at {args.oracle}", [
            "without it nothing is compared, and a share of functions that ran is not a share of functions that work",
        ])
    census = read_census(args.census)
    Path(args.workdir).mkdir(parents=True, exist_ok=True)
    # One directory for the children: what the workflow collected, plus a link for
    # every manifest image, so a package in the run is resolvable by its own soname
    # even when the collection missed its root.
    library_dir = library_directory(args.workdir, args.library_dir, args.manifest)

    # 1. The control first. If it does not come back matched, nothing below means
    # anything, so the run stops before measuring the corpus at all.
    manifest = control_manifest(args.control, args.workdir)
    header, buckets, _control_reasons, _oracle_reasons, _oracle_names = parse_harness(
        run_harness(args.harness, manifest, args.oracle, args.depths,
                    keep=harness_output_path(args, manifest)), args.depths)
    matched = buckets.get("matched qemu", 0)
    if matched != len(CONTROL_EXPORTS):
        # Name the export that did not match rather than only the count: the
        # aggregate says four of five and leaves the reader to guess which.
        per_export = []
        for name, address, _offset, _size in control_rows(manifest):
            line = run_one(args.harness, manifest, address, args.depths)
            per_export.append(f"{name} at 0x{address:x}: {line}")
        fail(5, "the control library did not come back matched through this path", [
            f"matched {matched} of {len(CONTROL_EXPORTS)} control exports",
            f"library {header.get('library')!r}, oracle {args.oracle}",
            *per_export,
            "a corpus share measured without a working control is a share of nothing",
        ])

    # 2. The corpus.
    rows = []
    totals = {name: 0 for name in ("functions", "lowered", "refused", "no body",
                                   "returned", "faulted", "matched", "differed",
                                   "not compared", "classified", "losses",
                                   "unclassified")}
    class_totals = {name: 0 for name in CLASSES}
    for path in args.manifest:
        kept = harness_output_path(args, path)
        text = run_harness(args.harness, path, args.oracle, args.depths, keep=kept,
                           library_dir=library_dir)
        header, buckets, reasons, oracle_reasons, oracle_names = parse_harness(text, args.depths)
        if header.get("functions in manifest") is None:
            fail(4, f"the harness printed no manifest size for {path}")
        row = {"library": header.get("library") or Path(path).stem,
               "package": header.get("package") or "",
               "digest": header.get("deb_sha256") or "",
               "functions": header["functions in manifest"]}
        for key, name in BUCKET_NAMES.items():
            row[name] = buckets.get(key, 0)
        if row["matched"] + row["differed"] == 0:
            # The lines the harness printed for this library are the evidence, and
            # the refusal is the moment they would otherwise be lost: they are
            # already on disk, and the tail of them goes in the message too, so a
            # reader of the log does not need the artifact to see why.
            fail(6, f"the oracle answered nothing for {row['library']}", [
                f"manifest {path}, oracle {args.oracle}",
                f"the harness output is kept at {kept}" if kept
                else "the harness output was not kept; pass --harness-out to keep it",
                "the last lines the harness printed for this library:",
                *text.strip().splitlines()[-12:],
                *(["the refused fixups, first ten:"] + refusal_excerpt(text)
                  if refusal_excerpt(text) else []),
                "an oracle that answers nothing and a corpus that agrees look the same in the output",
            ])
        row["share"] = 100.0 * row["matched"] / row["functions"] if row["functions"] else 0.0
        row["classes"] = {name: 0 for name in CLASSES}
        row["reasons"] = []
        row["manifest"] = path
        row["span"] = manifest_span(path)
        row["oracle_reasons"] = oracle_reasons
        row["oracle_names"] = oracle_names
        for section, count, reason in reasons:
            name = classify(section, reason)
            row["classes"][name] += count
            row["reasons"].append((count, name, reason))
        row["classified"] = sum(row["classes"].values())
        row["losses"] = row["faulted"] + row["refused"]
        # Not clamped. A clamp makes "more classes than losses" - a table that
        # cannot be true - look exactly like a table that closes, and that is how
        # the not-addressable reasons sat inside a population they were never in.
        row["unclassified"] = row["losses"] - row["classified"]
        rows.append(row)
        for name in totals:
            if name == "functions":
                totals[name] += row["functions"]
            else:
                totals[name] += row.get(name, 0)
        for name in CLASSES:
            class_totals[name] += row["classes"][name]

    corpus_share = 100.0 * totals["matched"] / totals["functions"] if totals["functions"] else 0.0

    # 3. The two numbers that must agree.
    if corpus_share > census["share"]:
        fail(7, "the harness reports more functions running than the census reports lowering", [
            f"harness: {totals['matched']} of {totals['functions']} = {corpus_share:.1f}%",
            f"census:  {census['lowered']} of {census['total']} = {census['share']:.1f}%"
            f" at {census['commit'] or 'an unnamed commit'}",
            f"read from {args.census}:{census['line_number']}: {census['line']}",
            "a share above the translate share is a harness bug, not a result",
        ])

    # 3b. The share cannot fall without someone saying so. A floor is not a target: it is
    # a number this job has published above, written down, so a regression is a reviewed
    # change to the floor rather than a quieter number in a log nobody keeps.
    if args.floor is not None and corpus_share < args.floor:
        fail(9, "the corpus share fell below the floor this job publishes against", [
            f"share: {corpus_share:.1f}% ({totals['matched']} of {totals['functions']})",
            f"floor: {args.floor:.1f}%",
            "the floor is committed beside the run in the workflow, with its derivation in",
            "a comment; lowering it belongs in the pull request that says what fell",
        ])

    # 4. Publish.
    print(f"run-share-corpus: depth {args.depths}, oracle {args.oracle}")
    print(f"census: {census['lowered']} of {census['total']} functions lower, "
          f"{census['share']:.1f}% at {census['commit'] or 'an unnamed commit'} "
          f"({args.census}:{census['line_number']})")
    print()
    head = ("library", "functions", "lowered", "matched", "differed",
            "not compared", "faulted", "share")
    print("  ".join(f"{name:>12}" if name != "library" else f"{name:<20}" for name in head))
    for row in rows:
        print(f"{row['library']:<20}" + "  ".join(
            f"{value:>12}" for value in (
                row["functions"], row["lowered"], row["matched"], row["differed"],
                row["not compared"], row["faulted"], f"{row['share']:.1f}%")))
    print(f"{'corpus':<20}" + "  ".join(
        f"{value:>12}" for value in (
            totals["functions"], totals["lowered"], totals["matched"], totals["differed"],
            totals["not compared"], totals["faulted"], f"{corpus_share:.1f}%")))
    print()
    print("the buckets are conditional on the faulted one: a function that did not enter is")
    print("not counted in any of them, so these counts are not a partition of the corpus")
    print()
    print(f"share of functions that ran and matched qemu: {totals['matched']} of "
          f"{totals['functions']} = {corpus_share:.1f}%")
    print("that is a share of functions this fixed input set reached, and a lower bound on")
    print("correctness - not a share of functions that work, and not a coverage claim")
    # The functions excluded because the reference engine died are not unmeasured:
    # the engine returned a value for them. A value returned for a program that
    # faults is the most severe disagreement there is, so it is counted as one -
    # and the disagreement rate is printed over both populations it can mean,
    # each labelled with the population it divides by, because leaving those
    # functions out flatters the engine and stating one rate without saying which
    # population it is over lets a reader take either.
    returned_where_faulted = 0
    oracle_unavailable = 0
    for row in rows:
        for _section, count, reason in row["oracle_reasons"]:
            if reason == "the oracle did not run":
                oracle_unavailable += count
            else:
                returned_where_faulted += count
    if returned_where_faulted or oracle_unavailable:
        # The same disagreements over the two populations they can be counted against.
        # Both are printed, each labelled, because a rate without its population is
        # the ambiguity this whole block exists to remove.
        answered = totals["matched"] + totals["differed"]
        rate_answered = (100.0 * totals["differed"] / answered) if answered else 0.0
        compared_honest = answered + returned_where_faulted
        counted = totals["differed"] + returned_where_faulted
        rate_counted = (100.0 * counted / compared_honest) if compared_honest else 0.0
        print()
        print("the disagreement rate, over both populations it can be counted against:")
        print(f"  {totals['differed']} of {answered} functions both engines answered"
              f" = {rate_answered:.1f}%")
        print(f"    population: matched {totals['matched']} + differed {totals['differed']};")
        print(f"    the {returned_where_faulted} the reference faulted on are left out")
        print(f"  {counted} of {compared_honest} functions that reached a verdict"
              f" = {rate_counted:.1f}%")
        print(f"    population: matched {totals['matched']} + differed {totals['differed']}"
              f" + reference faulted {returned_where_faulted};")
        print("    the same disagreements with those functions counted as disagreements")
        if oracle_unavailable:
            print(f"  {oracle_unavailable} functions are in neither population: the oracle")
            print("    did not run at all, so nothing was measured on either side")
        print("  the first rate is the one that flatters the engine, because a value")
        print("  returned for a program that faults is the most severe disagreement there")
        print("  is, not a function that was never measured")
    elif totals["differed"]:
        # Nothing was excluded, so there is one population and one rate. It is still
        # labelled, because an unlabelled rate is the thing this block was added for.
        answered = totals["matched"] + totals["differed"]
        print()
        print(f"disagreement rate: {totals['differed']} of {answered} functions both engines"
              f" answered = {100.0 * totals['differed'] / answered:.1f}%"
              if answered else "disagreement rate: no function was compared")
    crashes = []
    for row in rows:
        for _section, count, reason in row["oracle_reasons"]:
            if re.search(r"exited -\d+|signal", reason):
                crashes.append((row["library"], count, reason))
    if crashes:
        print()
        print("THE REFERENCE FAULTED WHERE THE ENGINE RETURNED. Read it as an engine")
        print("defect, not an instrument one: the guest function in the image calls through")
        print("a null function pointer, qemu runs the call and dies at address zero, and the")
        print("engine returned a value for it. Reproduced outside this job - -strace shows")
        print("the fault at si_addr=NULL, and -d in_asm ends the translation log on the")
        print("branch that goes there - so these are functions the engine should have faulted")
        print("on, and they are counted as disagreements in the rates above and in the table")
        print("below rather than dropped from the share:")
        for library, count, reason in crashes:
            plural = "function" if count == 1 else "functions"
            print(f"  {library}: {count} {plural}, {reason}")
            # Names beside the reason, from the harness's own per-function list. The
            # reason lines group functions, so the line above can stand for several;
            # the names below are the individual cases, which is what a writer needs.
            entries = next(r for r in rows if r["library"] == library)["oracle_names"]
            named = [entry["name"] for entry in entries
                     if entry["reason"][:160] == reason[:160]]
            if named:
                print(f"    named: {', '.join(named[:12])}"
                      + (f" and {len(named) - 12} more" if len(named) > 12 else ""))
    # The acceptance set for the engine defect above. A function that died in every
    # one of the ten re-runs is a property of the function under this oracle; one
    # that died in some of them is a count. Only the first kind can be an acceptance
    # criterion, because only the first kind is the same set in every run.
    every_time = []
    every_time_names = []
    every_time_members = []
    unnamed = 0
    for row in rows:
        for _section, count, reason in row["oracle_reasons"]:
            found = re.search(r"and (\d+) of 10 runs", reason)
            if found and found.group(1) == "10":
                every_time.append((row["library"], count))
                named = [(entry["name"], entry["address"]) for entry in row["oracle_names"]
                         if entry["reason"][:160] == reason[:160]]
                every_time_names.extend(name for name, _address in named)
                every_time_members.extend((row["library"], name, address)
                                          for name, address in named)
                unnamed += max(0, count - len(named))
    if every_time:
        total = sum(count for _library, count in every_time)
        print()
        print(f"fault parity: {total} functions died in all ten runs of the same image, so")
        print("their death is a property of the function under this oracle rather than of a")
        print("run, and the engine returned a value for every one of them. Those functions")
        print("are the acceptance set for fault parity: the engine must fault where the")
        print("program faults before this share can be called a share of functions that work.")
        for library, count in every_time:
            plural = "function" if count == 1 else "functions"
            print(f"  {library}: {count} {plural} died ten times out of ten")
        if every_time_names:
            print(f"  named: {', '.join(sorted(every_time_names))}")
        if unnamed:
            print(f"  {unnamed} of them are counted but not named: the harness lists at most")
            print("  40 per library, and an entry is named here only when its reason text")
            print("  agrees with the line it was grouped under")
            # The cap explains an unnamed member only when the set is at least the cap.
            # Below it, a member that cannot be named is the naming that broke.
            set_size = sum(count for _library, count in every_time)
            if set_size < 40:
                fail(11, "the fault-parity set has a member the harness did not name", [
                    f"{unnamed} of {set_size} members are unnamed, and the harness names up to",
                    "40 per library - so the cap is not the reason and the pairing is broken",
                ])
        print("  the reason lines group functions that died for the same reason; these names")
        print("  are the individual cases, and comparing them run to run is how a function")
        print("  that joins or leaves the set shows up. That comparison is the point: a set")
        print("  that changes between two runs at one corpus is a finding about the oracle,")
        print("  not a detail to absorb, because this set is the acceptance criterion for")
        print("  fault parity and it has to mean the same thing in every run to be one.")
    print()
    print("why the losses fall where they do, in the classes the milestone is written in:")
    print("every class line the report could read is listed below the table, so unclassified")
    print("is not a guess: it is the part of the losses that no class line reached")
    print()
    head2 = ("library",) + CLASSES + ("unclassified", "of losses")
    widths = [max(12, len(name)) for name in CLASSES] + [12, 12]
    print(f"{head2[0]:<20}" + "  ".join(
        f"{name:>{width}}" for name, width in zip(head2[1:], widths)))
    for row in rows:
        values = [row["classes"][name] for name in CLASSES] + [row["unclassified"], row["losses"]]
        print(f"{row['library']:<20}" + "  ".join(
            f"{value:>{width}}" for value, width in zip(values, widths)))
    totals_values = ([class_totals[name] for name in CLASSES]
                     + [totals["unclassified"], totals["losses"]])
    print(f"{'corpus':<20}" + "  ".join(
        f"{value:>{width}}" for value, width in zip(totals_values, widths)))
    print()
    print("an input-set loss is a function that dereferenced a pointer the fixed input never")
    print("gave it; an engine loss is an instruction or a mechanism the engine lacks; a loss")
    print("with no body in the map is a call or branch to an address the code map does not")
    print("cover, so the body was never offered - a unit-construction gap, not a translator")
    print("gap and not the input set; a harness loss is the oracle answering nothing; ambiguous")
    print("is where the output does not say which, and it is left visible rather than resolved;")
    print("unrecognised is the table saying it does not know the shape of the line at all - a")
    print("hole in the table, not a judgement, and it is kept apart from ambiguous so the two")
    print("cannot hide behind one word")
    print()
    print("every mechanism the harness named, with the count it printed:")
    print("a class line carries the address it faulted at, so one cause becomes one line")
    print("per address - the corpus prints thousands of lines for a handful of causes. The")
    print("lines are grouped by mechanism here, with the address count beside the function")
    print("count, because one cause seen in 1,100 places and 1,100 causes want different")
    print("work. The arithmetic is shown per library so a reader can check the table")
    print("against it, and an unplaced loss is one no class line accounted for - the")
    print("harness not naming it and the report not reading it look the same here")
    for row in rows:
        placed = sum(count for count, _name, _reason in row["reasons"])
        print()
        print(f"  {row['library']}: {row['losses']} losses = {row['faulted']} faulted"
              f" + {row['refused']} refused; {placed} placed by a printed class,"
              f" {row['unclassified']} unplaced")
        ordered = grouped_reasons(row)
        for (name, text), entry in ordered[:CLASS_LINES_SHOWN]:
            share = 100.0 * entry["count"] / row["losses"] if row["losses"] else 0.0
            print(f"    {entry['count']:6}  {share:5.1f}%  {entry['addresses']:5} addr"
                  f"  {name:<18}  {text}")
        if len(ordered) > CLASS_LINES_SHOWN:
            print(f"           ... {len(ordered) - CLASS_LINES_SHOWN} more mechanisms,"
                  " in the harness output and not in this summary")
        # The grouped lines name a mechanism; they do not name an address, and an
        # address is what a person needs to go and look at one case. A few concrete
        # lines under the heaviest ambiguous mechanism turn "42% ambiguous" into
        # something that can be opened, which is the difference between a class and
        # a lead.
        for (name, text), entry in ordered:
            if name != "ambiguous":
                continue
            same = [(c, r) for c, _n, r in sorted(row["reasons"], reverse=True)
                    if mechanism(r) == text]
            print(f"    the heaviest ambiguous mechanism in {row['library']}, in its own"
                  f" words - {entry['count']} functions over {entry['addresses']} addresses:")
            for count, reason in same[:3]:
                print(f"      {count:6}  {reason}")
            bands = {}
            for count, _n, reason in row["reasons"]:
                if classify("fault", reason) != "ambiguous":
                    continue
                band = address_band(reason, row.get("span"))
                bands[band] = bands.get(band, 0) + count
            if bands:
                print(f"    the {sum(bands.values())} ambiguous losses in {row['library']},"
                      " by where the faulting address falls:")
                for band, count in sorted(bands.items(), key=lambda item: -item[1]):
                    share = 100.0 * count / row["losses"] if row["losses"] else 0.0
                    print(f"      {count:6}  {share:5.1f}%  {band}")
            unbased = unbased_faults(row)
            if unbased:
                print(f"    the {len(unbased)} unbased faults in {row['library']}, by the "
                      "encoding at the faulting PC:")
                forms, outside, note = encoding_histogram(row, unbased)
                for name, count in sorted(forms.items(), key=lambda item: -item[1])[:8]:
                    share = 100.0 * count / len(unbased) if unbased else 0.0
                    print(f"      {count:6}  {share:5.1f}%  {name}")
                if len(forms) > 8:
                    print(f"           ... {len(forms) - 8} more encodings")
                if outside:
                    print(f"      {outside:6}  no function row covers the PC, so no encoding")
                if note:
                    print(f"      {note}")
            break
        if row["unclassified"]:
            print(f"    {row['unclassified']:6}  {'-':>5}  {'-':>8}  {'unplaced':<18}"
                  "  no class line accounted for these")
    unanswered = [row for row in rows if row["oracle_reasons"] or row["oracle_names"]]
    if unanswered:
        print()
        print("the functions the oracle would not answer for, by library and reason: where the")
        print("reference faulted, the engine had returned a value for that function, so it is")
        print("counted as a disagreement in the rates above and not dropped from them; where")
        print("the oracle did not run at all, nothing was measured on either side and it is in")
        print("no rate here. The names are listed so the count can be checked one at a time")
    for row in unanswered:
        total = sum(count for _section, count, _reason in row["oracle_reasons"])
        print()
        print(f"  {row['library']}: {total} functions the oracle would not answer for,"
              f" {row['not compared']} in the share row's not-compared column")
        for _section, count, reason in sorted(row["oracle_reasons"], reverse=True):
            print(f"    {count:6}  {reason}")
        if row["oracle_names"]:
            # The entries are dicts since the name and the reason were paired, and this
            # line was the one consumer still joining them as strings. It prints the
            # address with the name because the address is what an image is rebuilt
            # from, and the reason is already on the line above.
            print("    first: " + ", ".join(
                f"{entry['name']} at {entry['address']}" for entry in row["oracle_names"]))
    print()
    for row in rows:
        print(f"  {row['library']}: {row['digest'] or 'no digest'} ({row['package']})")

    if args.classes_out:
        written = write_classes(args.classes_out, rows)
        print(f"\n{written} class lines written to {args.classes_out}, which the summary")
        print("shows only the heaviest few of - the file is the record, not this table")

    if args.lock:
        fault_parity_lock(args.lock, every_time_members,
                          os.environ.get("GITHUB_RUN_ID", "an unrecorded run"))

    # A table where a class was placed for a loss that does not exist is wrong, and
    # a clamp would have hidden exactly that. Say so and stop the run.
    broken = [row for row in rows if row["unclassified"] < 0]
    if broken:
        fail(8, "the class table places more losses than the corpus has", [
            *(f"{row['library']}: {row['classified']} placed against {row['losses']} losses"
              for row in broken),
            "a class was counted for a function that is not a loss - the table is wrong,",
            "and subtracting to zero would have made it look like a table that closes",
        ])
    # The other direction, and the one that has bitten this instrument three times: a
    # loss no printed class line accounted for. It was printed and never failed, so a
    # class line that stopped being read would have shown up as a number in a log.
    unplaced = [row for row in rows if row["unclassified"] > 0]
    if unplaced:
        fail(10, "a loss no printed class line accounted for", [
            *(f"{row['library']}: {row['unclassified']} of {row['losses']} losses unplaced"
              for row in unplaced),
            "an unplaced loss is the harness not naming it or the report not reading it,",
            "and the two look the same here - so it stops the run rather than sitting in a",
            "column, because this is the class of bug that hid 240 engine losses once",
        ])
    return 0


if __name__ == "__main__":
    sys.exit(main())
