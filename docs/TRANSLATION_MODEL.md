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
- `BL` is a call to another function. It lowers to a call into the target's own
  trampoline; the target translates on its own terms, and if it cannot, this
  function is unsupported too.
- A branch whose target is **not** a leader inside the function, and every
  indirect branch (`BR`, `BLR`), is `UnsupportedInstruction` naming that word
  and offset. No fallback, no partial translation, and no guessing a target.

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
