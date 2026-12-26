# Translation model

This page records the decisions that every lowering family inherits. It exists
because the first six milestones were straight-line and could get away without
them, and control flow cannot.

## What a block is

A translation unit is one function. `getTrampoline` hands the translator a
function's instruction bytes, and the translator either emits a block for the
whole function or returns `UnsupportedInstruction`. That does not change.

Within a function, the unit of lowering is a **basic block**: a maximal run of
instructions with one entry and one exit. The leaders are the first instruction
of the function, the target of every branch inside the function, and the
instruction after every branch. The exit is the last instruction of the run: a
branch, a return, or the end of the function.

What each leaving instruction becomes:

- A branch whose target is a leader **inside** the function is a local jump. It
  lowers to a host jump to that leader's label, forwards or backwards, with no
  distance restriction.
- `RET` is a return. It leaves the function and returns to its caller.
- `BL` is a call to another function. The call is always emitted: it goes to a
  dispatch stub that resolves the target through the existing trampoline path at
  run time. A callee that cannot translate does not make the caller unsupported;
  the call fails when it is made, with an error naming the target address and the
  instruction that issued it.

  This is deliberate. The alternative, a translation-time rule that a caller is
  unsupported when its callee is, would make every function that calls libc,
  another object, or a PLT stub untranslatable, and the failure would show up as
  a collapsing translate rate rather than as one named instruction. The cost is
  that a call can fail after a block has been emitted, so the bridge has to carry
  that error back cleanly; that is cheaper than a call graph that silently prunes
  itself.
- A branch whose target is **not** a leader inside the function, and every
  indirect branch (`BR`, `BLR`), is `UnsupportedInstruction` naming that word
  and offset. No fallback, no partial translation, and no guessing a target.

## Staged limitations, stated so they are not surprises

- Indirect branches, `BR` and `BLR`, are unsupported and return an error. They
  need a guest-address-to-host-address map that does not exist yet.
- A direct branch to a target outside the function is unsupported: there is no
  block there and no fallback.
- `BL` is emitted and resolved at run time, so a call to a function that cannot
  be translated fails when it is made, naming its target, rather than removing
  its caller from the translated set.
- Flags are materialised into the frame byte rather than kept in host flags
  across instructions, which is correct first and fast later.
- The step budget is charged once per basic block, by that block's instruction
  count, at the block entry. Every executed instruction is charged exactly
  once, but a block can spend the last of the budget before it is checked, so
  the translated path can trip up to one block length after the interpreter
  would. Both paths then report the same error and return `u64::MAX`.

## Consequences that follow from it

- **Lowering is two-pass.** Pass one decodes the whole function, validates every
  instruction, and discovers the leaders. Pass two emits. An instruction that
  cannot be lowered is found before a single byte is emitted, which is the only
  way the W^X page and the cache stay honest.
- **The cache stores a function**, not a fragment, so a cache hit is still
  whole-function and the version constant keeps meaning what it says.
- **A guest branch target must be instruction-aligned, inside the function, and
  a leader.** Anything else is an error, not an address to jump to.

## Flags

NZCV has exactly one representation: the `NZCV_OFFSET` byte in the frame. Every
flag-setting instruction materialises it there, and every instruction that reads
flags reads that byte. Host flags may be used as an intermediate inside one
instruction's lowering, but they are never live across an instruction boundary.

This is slower than keeping NZCV in host flags across a run, and it is
deliberate: one representation is what makes a translated block agree with the
interpreter no matter where it was entered from, and it is what the differential
harness can compare directly. If a later milestone keeps flags in host
registers, it has to preserve this contract at every boundary where the
interpreter could observe them.

## How the differential harness checks it

Every fixture case compares the returned value, the whole guest register file,
`SP`, the full NZCV byte, and the final guest memory image. For control-flow
cases that means comparing flags even when nothing reads them, and comparing
them at every branch, not only at the return: a branch taken for the wrong
reason can still return the right number.

## Staging an instruction family

Ground rule 1 of the roadmap is interpreter first: a family lands as a decoder
arm plus an interpreter arm, checked against the oracle, and its lowering
follows in a later commit. That window is a real state of the code, so it has a
name here.

A family is staged by leaving its variant out of `is_supported` while the
decoder and the interpreter both handle it. `is_supported` is the explicit
refusal list: it names every variant the translator will not lower, so nothing
is refused by omission. The `lower` match names every variant in the enum, so
the compiler rejects a decoder variant nobody has thought about. The two lists
answer different questions, and the invariant between them is that everything
in `is_supported` has a lowering arm.

During a staged window `TranslatorInterpreterBackend` sends that function to
the interpreter, which is what the seam is for. As of v0.9 the window was
empty: every variant the decoder produced was lowered, so the fallback was
reachable only for a word the decoder itself rejects, and both backends refuse
that one. The v1.1 M3 decode opened it again, but not to the seam: `BR` and
`BLR` now decode and the translator refuses them by name until the indirect call
lands. What opened is the set of words a caller can be refused by name, not the
set that reaches the interpreter; the fallback is still reached only for a word
the decoder rejects. The seam stays for the next family.

## Families the engine does not support

The decoder is not a complete AArch64 decoder, and a gap that is only implied by
what the fixture corpus happens to contain is a gap nobody can see. These are
the families a compiler emits that the decoder refuses today, named here so the
list is visible and so the randomized oracle's generator can be checked against
it. A generated word from any of these families is a generator bug, not an
engine finding.

- **`ASRV`** (arithmetic shift right, register). `LSLV` and `LSRV` decode; the
  signed counterpart does not, so a right shift of a signed value is refused.
- **The bitfield extends** (`SXTB`, `SXTH`, `SXTW`, `UXTB`, `UXTH`). The plain
  shifted-register forms decode; the sign- and zero-extending bitfield forms do
  not, so a conversion that narrows or widens an integer is refused.
- **`LDRSW` with an unsigned offset.** The register-offset form decodes; the
  unsigned-offset form does not, so a 32-bit sign-extending load through a
  constant offset is refused.

One refusal is not a gap: a `B.cond` with condition `1111`. That encoding is
reserved in the architecture, so no compiler emits it, and the decoder is right
to refuse it.
