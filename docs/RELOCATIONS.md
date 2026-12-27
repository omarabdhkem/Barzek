# Relocations

This is the problem statement for v1.1 M1, written before the code. It says what
the loader did when it was written, what a relocation has to produce, which types are
implemented, which are refused by name, and how each is proved.

## The problem

The loader copies a library's `PT_LOAD` segments into a private image and reads
the dynamic symbol table. It ignores the relocation tables entirely, so every
word in that image is the file's bytes, unchanged.

For a shared object that is wrong. `ET_DYN` objects are linked as if they load at
address zero, and the relocation tables are what turn that into addresses in the
image the loader actually produced. A `.got` slot holding `0` is not a slot
holding the wrong value: it is a slot holding no address at all. The first
indirect call through it jumps to zero.

At the time this was written that was silent: nothing in the loader looked at the
relocation tables, so nothing could report that a library needed them. That is the
failure this milestone removes: after M1, a library whose relocations the loader
cannot apply fails at `loadLibrary` with the type, the offset and the symbol named.

## What the numbers are

Measured on Debian trixie `libc6 2.41-12+deb13u5` arm64 (`libc.so.6`), the object
`scripts/corpus.lock` pins at
`0966fc3da1a26cc57647c68b5736f791b6e7eb498173a7993f63b6c89b4ed4f5`, and the same object
the coverage harness uses. The counts below are identical in `2.41-12+deb13u6`. This page
named that version from its first commit, the counts were recorded twenty minutes later,
and the lock was created two hours after that: the measurement predates the lock and named
the object that was on hand. Both objects were counted separately and agree on every row.

| Section | Entries | Types |
| --- | --- | --- |
| `.rela.dyn` | 81 | `R_AARCH64_GLOB_DAT` 59, `R_AARCH64_TLS_TPREL64` 14, `R_AARCH64_ABS64` 8 |
| `.rela.plt` | 20 | `R_AARCH64_JUMP_SLOT` 18, `R_AARCH64_IRELATIVE` 2 |
| `.relr.dyn` | 34 | 1094 `R_AARCH64_RELATIVE` fixups, packed |

1195 fixups in total. The type set is small and stable across glibc versions;
what varies is the count. A small library typically has only `RELATIVE` and
`JUMP_SLOT`.

## The four terms

- `B`: the load base, the address the image was actually placed at.
- `P`: the place, the offset inside the image where the result is written.
- `S`: the symbol's address in this image, `B + st_value`.
- `A`: the addend, from the relocation entry or the place itself.

## Implemented

| Type | Number | What it writes | Why |
| --- | --- | --- | --- |
| `R_AARCH64_RELATIVE` | 1027 | `B + A` | The most common fixup by far, and the only one `.relr.dyn` encodes |
| `R_AARCH64_ABS64` | 257 | `S + A` | Absolute 64-bit data pointer to a symbol in this object |
| `R_AARCH64_GLOB_DAT` | 1025 | `S` | A `.got` slot for a symbol in this object |
| `R_AARCH64_JUMP_SLOT` | 1026 | `S` | A `.got.plt` slot, bound eagerly rather than lazily |

`.relr.dyn` is decoded and applied as `RELATIVE`: its entries are a bitmap over
consecutive places, and treating each one as anything else would write the wrong
word. It is not optional, because it is where 1094 of the 1195 fixups above live.

Every applied fixup is checked before it is written: the place must lie inside
the image and be 8-byte aligned, the symbol index must be inside the dynamic
symbol table, and the symbol must be defined in this object. A fixup that fails a
check is an error, not a skip.

### What that means for `libc.so.6`

Classifying all 1195 fixups in that object against these rules:

| Outcome | Count |
| --- | --- |
| applied | 1156 |
| refused: `TLS_TPREL64`, needs M5 | 14 |
| refused: `IRELATIVE`, needs guest code at load | 2 |
| refused: undefined symbol, imported from the dynamic linker | 23 |
| **total** | **1195** |

The four rows add up: 1,156 applied + 39 refused (14 + 2 + 23) = 1,195, the
number of fixups in the object. The applied count was published here as 1,179,
which is 1,156 + 23: the undefined-symbol refusals were counted as applied and
as refused at once. A fixup that names a symbol imported from another object is
refused, not applied, so 1,156 is the number this record should have carried.

**This table is a classification, not a load.** No run of the loader produced
1,156: the count classifies the object's relocation tables against the
implemented-type rules, outside the loader, and it is `docs/ROADMAP.md`'s split
that adds up to it (1,094 `RELATIVE` from RELR, 50 `GLOB_DAT`, 5 `JUMP_SLOT`, 7
`ABS64`). A load cannot produce it, because `libc.so.6` carries fixups this
milestone refuses and a refused fixup ends the load before any fixup is written.
The 39 is a single-object count for the same reason: it classifies the object
alone, and 23 of it are the imports that only a load without the dynamic linker
in scope refuses. `LibrarySet::inspect` over the same directory binds all 22 of
those symbols, `__tls_get_addr` included, so a load with `ld-linux-aarch64.so.1`
in the directory refuses the 14 `TLS_TPREL64` and the 2 `IRELATIVE` and nothing
else. The pages that carried this number as the loader's have been corrected;
what it is, is the classification above.

The 23 relocations name **22 distinct symbols**: `_rtld_global` takes two of them,
one `GLOB_DAT` and one `ABS64`. Of the 23, 13 are `JUMP_SLOT`, 9 are `GLOB_DAT`
and 1 is `ABS64`. A reader counting names here will find one fewer than the count
above, and this is why.

The last row is the one worth knowing before M7. `libc.so.6` takes the addresses
of `_dl_argv`, `__rseq_offset`, `__pointer_chk_guard`, `__libc_enable_secure`
and `__stack_chk_guard` from `ld-linux-aarch64.so.1`. A loader that resolves no
other object cannot bind them, so a standalone `libc.so.6` does not load after
M1 even though every fixup it applies is correct. That is not a defect in the
relocation code; it is the boundary this milestone draws. It is why v1.1 has a
symbol-binding milestone (M2) between relocations and the rest, rather than a
narrower M7 that would pass by choosing an easier library.

## Refused, by name

| Type | Number | Why it is refused rather than approximated |
| --- | --- | --- |
| `R_AARCH64_TLS_TPREL64` | 1030 | Needs a thread pointer and a TLS block, which is v1.1 M5. Writing `B + A` here would produce a plausible-looking offset into nothing |
| `R_AARCH64_IRELATIVE` | 1032 | The addend is the address of a resolver function in the guest, and the fixup is the result of calling it. Applying it means running guest code during load, which is a different milestone and a different safety argument |
| anything else | | Unknown is not "no fixup": it is an error that names the type, the offset and the symbol |

The error is `ElfError::Unsupported`, and it reads, for example:

```
unsupported ELF image: unsupported relocation R_AARCH64_TLS_TPREL64 (1030) for symbol `add` at offset 0x400
```

**The error reports the whole set, not the first fixup it meets.** Since #183 the
loader plans every object in the set, collects every fixup it refuses, and fails
once with all of them: one line per refusal, each naming its type, its offset and
its symbol, in the order the relocation tables list them, under a line that says
how many there are. A single refusal still reads as the line above, with no count
line, so a reader who has seen the old message recognises the new one. The
refusal list itself is unchanged: `TLS_TPREL64` and `IRELATIVE` stay refused, and
so does every type this milestone does not implement.
## What this milestone does not do

This describes M1 at `d70652b`. Symbol binding across objects landed in v1.1 M2 at
`41db9b1`, so the first bullet below is the M1 record rather than what the loader does
now.

- **No symbol binding across objects.** `DT_NEEDED` was ignored until v1.1 M2
  (`41db9b1`), so an undefined symbol had no address to take and a `GLOB_DAT` or
  `JUMP_SLOT` for one was refused, not resolved to zero.
- **No lazy binding.** `JUMP_SLOT` is resolved at load time or refused.
- **No RELRO.** The image is writable private memory either way, and it is never
  executable.
- **No copy relocations, no TLS, no `DT_TEXTREL` handling.**

## How it is proved

1. **A unit test per type** on a synthetic ELF built in memory: the fixup is
   applied, and the word at the place equals the formula above, computed
   independently in the test rather than by the same helper the loader uses.
2. **A refusal test per refused type**, asserting the error names the type and
   the offset. A test that only asserts "an error happened" would pass on a
   loader that refused everything.
3. **A real object, on the side it can prove.** `libc.so.6` is refused, and the
   refusal names `R_AARCH64_TLS_TPREL64 (1030) at offset 0x1afd58`, the first
   fixup the loader cannot honour. That is the honest state: the fixture tests
   prove the application, and this object proves that a real library's first
   unhonourable fixup stops the load with a message instead of leaving a zero in
   a pointer word.
4. **No regression.** The differential suite passes unchanged, and the real-code
   coverage numbers from `docs/COVERAGE.md` do not move down: relocations change
   what a loaded image contains, not which instructions lower.
