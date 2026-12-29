#!/usr/bin/env python3
"""Compare this engine's decode against capstone over a real binary.

A decode bug is invisible to everything else in this repository: the translator
and the interpreter share the decoder, so they agree with each other whatever it
says, and a run only shows the consequence as a wrong value far from the cause.
capstone is the only independent opinion on decode that we have, which is why
this script exists.

Usage, with the engine built first:

    cargo build -p translation-core --example decode_words
    ./target/debug/examples/decode_words <binary> > /tmp/ours.txt
    python3 scripts/decode_diff.py <binary> /tmp/ours.txt

It prints three things:

  1. the classes where our mnemonic and capstone's differ, by count, with one
     example each - grouped, because a flat list of thousands of lines is not a
     result;
  2. the words we accept that capstone refuses;
  3. the words we refuse that capstone accepts, by capstone mnemonic.

Requires `capstone` (`pip install capstone`). Words are disassembled one at a
time rather than in a linear sweep: a sweep stops at the first data word and
everything after it is lost.
"""
import re
import sys
from collections import Counter

from capstone import CS_ARCH_ARM64, CS_MODE_ARM, Cs

sys.path.insert(0, __file__.rsplit('/', 1)[0])
from decode_render import mnemonic as our_mnemonic

# Aliases are one class: the same encoding printed two ways is not a
# disagreement, and listing them separately buries the real ones.
ALIASES = {
    'mvn': 'orn', 'ldnp': 'ldp', 'stnp': 'stp',
}
# The conditional-select family used to be collapsed here, which hid both
# directions of its disagreement: our renderer printed `csel-alias` for forms
# capstone names `csinc`, and `cset` for forms it names `cset`. The renderer now
# prints the alias the manual gives, so the two sides agree by name and any
# difference left is real.
# LDAR/LDARB/LDARH and LDXR/LDAXR are *not* aliases of LDR: they are separate
# encodings with their own semantics, and mapping them onto the plain form here
# would hide exactly the kind of disagreement this script exists to find. They
# were mapped once, and it hid two of them.


# The vector forms are the plain mnemonic with a width-carrying register, so
# capstone says `ldr q20, [x24]` where the width is in the operand and the
# mnemonic is `ldr`. Our renderer puts the width in the mnemonic instead, on
# purpose: a decoder that reads the wrong width then prints a different name
# rather than a name that hides it. Folding capstone's operand into its mnemonic
# here is what lets the two be compared without throwing the width away.
def capstone_mnemonic(instruction):
    mnemonic = instruction.mnemonic
    if mnemonic in ('ldr', 'str', 'ldur', 'stur'):
        operand = instruction.op_str.split(',')[0].strip()
        if len(operand) >= 2 and operand[0] in 'bhsdq' and operand[1].isdigit():
            return mnemonic + operand[0]
    return mnemonic


def executable_sections(path):
    """Map every executable byte range in the file to its section name.

    Without this the refusal list is mostly `.rodata`: capstone disassembles
    anything, so a data word whose top bits happen to look like an opcode comes
    back as an instruction this engine refuses, and the count reads like an
    engine gap. Three of the four largest classes in the first run of this script
    were exactly that - 799 words of literal-load-shaped data that never
    executes. A count is not a finding until you know what it counted, so the
    section a word came from is printed with the word.
    """
    data = open(path, 'rb').read()
    if data[:4] != b'\x7fELF' or data[4] != 2:
        return []
    order = 'little' if data[5] == 1 else 'big'

    def u(field, size):
        return int.from_bytes(data[field:field + size], order)

    shoff, shentsize, shnum, shstrndx = u(0x28, 8), u(0x3A, 2), u(0x3C, 2), u(0x3E, 2)
    if shoff == 0 or shnum == 0:
        return []
    headers = []
    for index in range(shnum):
        base = shoff + index * shentsize
        headers.append({
            'name': u(base, 4), 'type': u(base + 4, 4), 'flags': u(base + 8, 8),
            'offset': u(base + 0x18, 8), 'size': u(base + 0x20, 8),
        })
    names_at = headers[shstrndx]['offset'] if shstrndx < len(headers) else 0
    ranges = []
    for header in headers:
        if not header['flags'] & 0x4:      # SHF_EXECINSTR
            continue
        if header['type'] == 8:            # SHT_NOBITS: no bytes in the file
            continue
        start = names_at + header['name']
        end = data.index(b'\x00', start)
        ranges.append((header['offset'], header['offset'] + header['size'],
                       data[start:end].decode('ascii', 'replace')))
    return ranges


def section_of(ranges, offset):
    for start, end, name in ranges:
        if start <= offset < end:
            return name
    return None


def capstone_words(path):
    data = open(path, 'rb').read()
    engine = Cs(CS_ARCH_ARM64, CS_MODE_ARM)
    decoded = {}
    for offset in range(0, len(data) - 3, 4):
        instruction = next(engine.disasm(data[offset:offset + 4], offset), None)
        if instruction is not None:
            decoded[offset] = (capstone_mnemonic(instruction), instruction.op_str)
    return decoded, len(data) // 4


def main():
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    path, ours_path = sys.argv[1], sys.argv[2]
    capstone, total = capstone_words(path)
    ranges = executable_sections(path)

    ours = {}
    for line in open(ours_path):
        offset, word, kind, rest = line.rstrip('\n').split(' ', 3)
        ours[int(offset, 16)] = (int(word, 16), kind, rest)

    classes = Counter()
    example = {}
    accept_refuse = []
    refuse_accept = Counter()
    refuse_accept_text = Counter()
    refuse_example = {}

    for offset, (word, kind, rest) in ours.items():
        theirs = capstone.get(offset)
        if kind == 'OK':
            if theirs is None:
                accept_refuse.append((offset, word, rest))
                continue
            mine = our_mnemonic(rest)
            theirs_name = ALIASES.get(theirs[0], theirs[0])
            if mine != theirs_name:
                classes[(mine, theirs_name)] += 1
                example.setdefault((mine, theirs_name),
                                   (offset, word, rest, theirs[0] + ' ' + theirs[1]))
        elif theirs is not None:
            # Counted per section, not per class with the section printed beside
            # one example: a line that shows `472 fmov ... [.text]` reads as 472
            # words in .text when the 472 is the whole-file count and only the
            # example is in .text. A number and a section that can come apart in
            # one line is a defect in the line.
            refuse_accept[theirs[0]] += 1
            if section_of(ranges, offset):
                refuse_accept_text[theirs[0]] += 1
            # Prefer an example inside an executable section, so the line does
            # not show a data word beside a count that is mostly code. The first
            # run of this split showed `476 fmov` with an SVE data word as its
            # example, which is how a 472-in-.text class was read as data.
            if theirs[0] not in refuse_example or (
                    section_of(ranges, offset)
                    and not section_of(ranges, refuse_example[theirs[0]][0])):
                refuse_example[theirs[0]] = (
                    offset, word, rest, theirs[0] + ' ' + theirs[1])

    accepted = sum(1 for _, (_, kind, _) in ours.items() if kind == 'OK')
    print(f'{path}: {total} words, {accepted} accepted by this engine, '
          f'{total - accepted} refused')

    print()
    print('=== classes where our mnemonic and capstone differ')
    for (mine, theirs), count in classes.most_common(40):
        offset, word, rest, capstone_text = example[(mine, theirs)]
        print(f'{count:7d}  {mine:16s} vs {theirs:12s} {offset:#08x} {word:08x} '
              f'cap: {capstone_text[:40]:42s} ours: {rest[:70]}')

    print()
    print(f'=== we accept, capstone refuses: {len(accept_refuse)}')
    for offset, word, rest in accept_refuse[:10]:
        print(f'  {offset:#08x} {word:08x} {rest[:80]}')

    print()
    executable = sum(refuse_accept_text.values())
    print(f'=== we refuse, capstone accepts: {sum(refuse_accept.values())} '
          f'({executable} in an executable section, '
          f'{sum(refuse_accept.values()) - executable} in data)')
    print('    a refusal in data is not an engine gap: capstone disassembles')
    print('    anything, so a data word can come back as an instruction.')
    print('    the two counts on each line are split by section, so neither')
    print('    number can be read without its section.')
    for name, count in refuse_accept.most_common(30):
        offset, word, rest, capstone_text = refuse_example[name]
        inside = refuse_accept_text[name]
        print(f'  {count:7d} ({inside:6d} .text, {count - inside:6d} data) '
              f'{name:14s} {offset:#08x} {word:08x} '
              f'cap: {capstone_text[:32]:34s} ours: {rest[:34]}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
