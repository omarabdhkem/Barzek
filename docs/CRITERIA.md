# The criterion that cannot be checked as written

M1 and M4 were the two beta gates whose pass criteria were worded in terms this engine
did not have. Both were wording defects rather than gaps in the work, and this page states
the wording each carried, why it failed, and the wording that replaced it.

**M1 is closed.** Its criterion was rewritten, the code half was met at `d70652b` with the
refusals naming the symbol from `d107d53`, and the publication half - the counts published
against the `sha256` of the object `scripts/corpus.lock` pins - is met. **M4 is the one
still open**, for the reason its section gives. Changing M4's row in `docs/ROADMAP.md` is a
separate edit, made once this wording is agreed.

## M1 relocations

**The wording it carried** (`docs/ROADMAP.md`, "v1.1 M1", before that row was
rewritten): "an `ET_DYN` object whose `.rela.dyn` uses the supported types loads through
`loadLibrary`, and every relocated word points at the guest address the type says it
should."

**Why it could not be checked.** `loadLibrary` is a member of `NativeBridgeItf`, the Android
entry point this bridge implements: the struct member is `.loadLibrary =
oem_nb_load_library` in `crates/proxy-bridge/src/itf/native_bridge_itf.c:57`, the
implementation is `crates/proxy-bridge/src/native_bridge.rs`, and the struct itself is at
`crates/proxy-bridge/src/abi.rs:71`. It is not in `abi_bridge.rs`, which is the SysV
entry-stub module. So the name refers to the ABI a guest runtime would call us through,
not to how the engine loads anything. An engine-side criterion that names it can only be signed by running under
ART, which is the bridge interface's milestone and not M1's. Read literally, the gate
stays open until the Android work lands, which inverts the order of the release.

**The applied types, named here so the criterion can be read without another document.**
`R_AARCH64_ABS64`, `R_AARCH64_GLOB_DAT`, `R_AARCH64_JUMP_SLOT` and `R_AARCH64_RELATIVE`,
plus the packed `RELR` table (`apply_relr_table`). Everything else is refused, and the two
that matter for the corpus are refused by name: `R_AARCH64_TLS_TPREL64` (M5) and
`R_AARCH64_IRELATIVE` (M5b).

**Rewritten criterion.** An `ET_DYN` object whose `.rela.dyn` and `.relr.dyn` use only
those types maps through `LoadedLibrary::load` (`crates/proxy-bridge/src/elf.rs`),
and after `apply_relr_table` and the relocation pass every relocated word holds the
guest address its type says it should: `RELATIVE` and `RELR` entries at the object's
own load base plus addend, `GLOB_DAT`, `JUMP_SLOT` and `ABS64` entries at the resolved
guest address of the named symbol. Every unsupported type is refused with an error
naming the type, the offset and the symbol.

**What makes it checkable.** Three things, all of which either exist or are named:

1. A fixture per applied type whose expected words are computed from the object's own
   headers rather than typed by hand.
2. One real object from the pinned corpus, with the applied and refused counts
   published against its `sha256` in `scripts/corpus.lock`.
3. The refusal path: for each unsupported type in the corpus, an error naming type,
   offset and symbol. A refusal with no name is a failure of the criterion, not a
   detail of it.

**Where it stood, and what closing it needed.** 1,156 of `libc.so.6`'s
1,195 fixups apply at `59ac43d`; the 39 refusals are 14 `TLS_TPREL64` (M5), 2 `IRELATIVE`
(M5b) and 23 against symbols imported from `ld.so`, which closed in M2 at `41db9b1`:
those imports bind to the linker's own copies when it is in the directory the caller
names, and are refused by name when it is not, so the count above is the M1 record
rather than the loader's present state.

Those three groups are other milestones' work. What M1 had left was the second checkable
clause, and it was a publication gap rather than a code gap: the counts were published
without the hash of the object they were measured on.

The refusal path names the symbol. All three arms carry it - `TLS_TPREL64`, `IRELATIVE`
and the unknown-type fallthrough, all in `crates/proxy-bridge/src/elf.rs` - and that
was closed in #137, merged at `d107d53`. The fixtures exist too: one covers the four
explicit types, one covers the `RELR` bitmap, and each expected word is the loaded base
plus the fixture's own declared `st_value` or addend rather than a value read back from the
loader.

"The applied and refused counts published against its `sha256` in
`scripts/corpus.lock`" is met now that `RELOCATIONS.md` names the object the lock pins,
`libc6 2.41-12+deb13u5` at
`0966fc3da1a26cc57647c68b5736f791b6e7eb498173a7993f63b6c89b4ed4f5`, beside the counts,
and records that the same counts hold in the `2.41-12+deb13u6` the page used to name. Both
objects were counted separately and agree on every row, so the numbers reproduce from the
locked object and not only from the one that was on hand when they were recorded.

## M4 syscall surface

**Current wording**, the milestone's own Pass criterion in `docs/ROADMAP.md`: "a guest
that calls each supported number returns what the host call returns, through the same trap
path the translated code uses. An unsupported number returns an explicit error naming it;
it never reaches the host as an accidental call. The supported set is listed in the
contract."

**What that criterion does establish, and what it does not.** It is a real condition and
it is checkable in shape: a call returns what the host returns, an unsupported number
errors by name, and nothing falls through to the host by accident. One thing is missing,
and it is not pedantry; a second was missing and it is closed.

It never says which ABI the call is made in on each side. "Returns what the host call
returns" is ambiguous the moment the two ABIs disagree about the register that carries the
number, the register that carries the result, or the convention the arguments arrive in,
and Linux AArch64 and Linux x86-64 disagree about all three. Two implementers can both
satisfy the sentence above and produce engines that are not the same thing.

And "the supported set is listed in the contract" was not true when this page was
written: `docs/NATIVE_BRIDGE_CONTRACT.md` had no syscall list in it. A criterion that
defers its own scope to a document that does not contain it cannot be signed, because
there is nothing to check the implementation against. The contract carries the list now,
in section 11, and the criterion points there.

**Rewritten criterion.** A syscall made by translated guest code reaches the host kernel
through the engine's syscall path and returns to the guest in guest ABI terms. The terms
themselves - the number mapping, the argument registers, the result register and the
refusal for an unsupported number - are section 11 of
[`NATIVE_BRIDGE_CONTRACT.md`](NATIVE_BRIDGE_CONTRACT.md) and are not restated here; the
criterion is that the implementation meets them.

**The list has one home, and it is not this page.** The supported set is section 11 of
[`NATIVE_BRIDGE_CONTRACT.md`](NATIVE_BRIDGE_CONTRACT.md), which is where M4's criterion
points and where an addition is made: a syscall not on that list is out of scope by name,
and adding one is an edit to that section rather than an implementation detail. The set is
**provisional** there: the pinned corpus's own `SVC` inventory is enumerated at M4's start,
and the list is then replaced by the enumerated one in a single edit. This page used to
carry the list itself, which gave the set two homes and a criterion that could be signed
against the wrong one.

**What makes it checkable.** For each syscall on the list, a fixture that makes the call
from translated code, compared against `qemu-aarch64` running the same call on the same
host in the same run, plus a refusal test asserting the named error for one number that is
not on the list.

**Where it stands today.** Not started. The census attributes 168 functions solely to
`SVC` and 495 with it among their causes. Those counts are carried by
`docs/COVERAGE.md` at `2a7d8c7`; they were measured at `247ec72`, where that page has no
cause table at all.

## The order this implies

Neither criterion needed code before it could be agreed, and neither is blocked by the
other. M1's is agreed and its row in `docs/ROADMAP.md` is edited; M4's is agreed here and
its row is not. Agreeing them is what turned two gates from "not started" into "not
started, with a definition of done".
