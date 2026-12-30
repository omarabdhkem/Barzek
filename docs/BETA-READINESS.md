# Beta readiness: the nine rows and the safety row, read against the tree

`docs/RELEASE_BOUNDARY.md` names nine things a `v1.1.0-beta` contains. This page
is those nine rows read against the tree at **`6758321`**, one line each, with
the evidence and where it was measured. It is a reading, not a decision: the tag
is the owner's, and nothing here is a promise that a row will close on any day.

Each row gets one verdict - **met**, **met with a caveat**, or **not met** - and
a row that is not met says what would meet it and how far off that is. "Not met"
alone is not something a person can decide on.

## The rows

| # | row | verdict at `6758321` | evidence | if not met: what meets it, and how far off |
| --- | --- | --- | --- | --- |
| 1 | **M1 relocations** | **met** | `guest::elf::tests::applies_the_four_supported_relocation_types`, `refuses_an_unknown_relocation_type` (naming the type and offset), `refuses_an_unnamed_relocation_without_inventing_a_symbol`; the real object's counts are in [`RELOCATIONS.md`](RELOCATIONS.md) against the `sha256` in `scripts/corpus.lock`: 1,156 of `libc.so.6`'s 1,195 fixups applied, 39 refused by name, and the 39 are the other milestones' (14 `TLS_TPREL64`, 2 `IRELATIVE`, 23 against `ld.so` imports) | - |
| 2 | **M2 symbol binding** | **met** | `guest::elf::binding_tests::refuses_an_import_no_loaded_object_defines` (symbol, offset and soname), the binding tests behind [`SYMBOLS.md`](SYMBOLS.md); `libc.so.6`'s 22 imports are classified there | - |
| 3 | **M3 inter-function calls** | **part met** | the direct call works (`guest::elf::tests::a_function_that_calls_and_returns_runs_through_a_map_from_a_loaded_object`), the PLT stub lowers (`translator::tests::resolves_a_plt_stub_through_its_got_slot`), and `BR`/`BLR` now lower and execute on both backends (`tests/indirect_calls_arm64.rs`, qemu-backed). **Supporting the family left the function count exactly where it was**: libc is 673 of 2,683 before and after, and the indirect cause is +0 functions on its own, because no libc function carries a `br` or `blr` without also carrying a cause that travels with it - a target the analysis resolves to a GOT slot with nothing in it (refused by name, which is the designed behaviour), or a call to a body outside the unit. The instruction was the cheap half of the row and it was not the row's size; the count is the same and the row is not closer to met than the measurement below makes it | the depth measurement the criterion names, stated so it can be measured: for each function in the pinned corpus, how many same-object call levels the unit must include before the function returns what `qemu-aarch64` returns, reported as the smallest depth at which the corpus's run share stops rising. That is a run-time measurement, so it needs the row 8 harness; it cannot be read off the translate census. The depth criterion has to be fixed by that measurement, not guessed |
| 4 | **M3b the bitfield family** | **not met** | [`BITFIELD.md`](BITFIELD.md): baseline 1,292 of 9,325 functions lower at `2a7d8c7`, the bitfield row 345 sole and 952 affected. The current corpus census in [`COVERAGE.md`](COVERAGE.md) still lists the bitfield family as a blocker unlocking **576** functions | the remaining bitfield forms, then a re-run of the census with the row at zero sole causes. How far off: the family is still the largest single named blocker in the corpus table, and the pass number is 345 newly translated functions |
| 5 | **M4 syscall surface** | **not met** | no syscall path exists: the test list carries no syscall test, and the guest's `svc` surfaces as `GuestException` for the caller to answer rather than being mapped and issued | the trap path, the AArch64-to-x86-64 number map, the argument register shuffle, and the error convention; then one fixture per supported number and a refusal that names an unsupported one. How far off: nothing of it is built, and it is the one row with no partial credit in the tree |
| 6 | **M5 TLS, the models the corpus uses** | **not met** | one half exists: `guest::elf::tests::applies_a_tls_tprel64_fixup_as_its_offset_plus_addend`. Neither half of the criterion is met - `libstdc++` does not load with no refused fixup, and no function reads or writes a thread-local through a `TLSDESC` descriptor under the engine | `TLSDESC` (and the initial-exec path) in the loader and the translator, then a differential against qemu for a function that reads and writes a thread-local. How far off: `libstdc++`'s refusal count is the measure, and it is not zero |
| 7 | **M5b ifunc resolvers** | **met with a caveat** | `guest::elf::binding_tests::libc_loads_and_its_ifunc_slots_resolve` - `libc.so.6` loads through the engine and both `IRELATIVE` slots resolve, with the engine's capability word written before the resolvers run ([`IFUNC-SLOTS.md`](IFUNC-SLOTS.md)) | the caveat is the second half of the criterion: a call through **each** of `memchr` and `strlen` compared with qemu, and the ordering fixture whose resolver depends on a relocated pointer. The loading half is done; the call half has one test, not two, and the ordering fixture is described on the page rather than in a test |
| 8 | **M6b the run-share harness** | **not met** | no harness reports a run share: `scripts/` has the oracle harnesses and the blocker report, and neither enters functions in a loaded object to count what returned and matched | the harness the criterion describes - control library, every function attempted, per-library and corpus shares with digests and commit. How far off: `barzek-run` enters one function at a time and the corpus-runs milestone used it that way; turning that into a harness is a tool, not an engine change, but it does not exist yet |
| 10 | **safety: a guest cannot reach the host** | **not met** | on 30 December a guest `movi vD.2s, #imm` made the translator emit a store to host address `0x8`: `barzek-run <pinned libc> copysignf 1 2` died with SIGSEGV, and the two words alone reproduce it (fixed in `be7a520`). It is the only instance found, not the only one possible - the failure shape is compute an address into a register, clobber it, store through it, and stores written as raw bytes are invisible to a grep | the criterion this row should carry: **no instruction the translator accepts can cause a write outside the guest's address space**, proved per family, or by the child-process runner over the whole corpus with a crash counted as a bucket. How far off: the crash is fixed and no test would have caught it - every existing vector fixture wrote the `Q=1` form, so the `Q=0` path was lowered and never entered. The guard is the runner, and it does not exist yet |
| 9 | **the beta demonstration** | **met with a caveat** | `libc.so.6` loads through the engine, and a named function in it that calls another - `jrand48_r` calling `drand48_iterate` - returns what `qemu-aarch64` returns; [`MILESTONE-CORPUS-RUNS.md`](MILESTONE-CORPUS-RUNS.md) records it with the commit | the caveat is the criterion's last clause, "the harness reports it running": the demonstration runs through `barzek-run` and a test, and the harness that would report it is row 8, which is not met. If the demonstration is judged on evidence rather than on the harness, it is met; if the harness is part of it, it inherits row 8 |

## What the table says

**Two rows met, two met with a caveat, six not met.** The caveats are both
harness-shaped: row 9 wants a harness that does not exist, and row 7 wants a
second call and an ordering fixture.

The six are not close in cost. Rows 3 and 7 are small and specific - one
instruction family, and two tests. Row 4 is a named family with a measured
number attached. Rows 5, 6 and 8 are each a tool or a subsystem that does not
exist yet, and M6b is the one that decides whether anybody can answer "how much
of a real library runs" with a number rather than with one demonstration.

**Row 10 is not one of the release boundary's nine.** It is added here on the
director's instruction after the 30 December crash, because every other row asks
what the engine can do and none asks what it can be made to do to its own host.
A guest instruction that writes host address `0x8` is not a wrong answer and not
a guest fault: it is guest-controlled code running in the host process. It is
listed as not met until a runner proves the corpus cannot do it again.

**The honest summary for a person deciding:** the beta's gate as written is not
met today, and the reason is not the work of the last week. The milestones that
closed today are the Advanced SIMD and corpus-runs pair, which are the
demonstration's evidence and the coverage instrument; they are not rows 3 to 8.

## Where this page can be wrong

Every verdict above is a reading of the tree at one commit, and readings go
stale. The evidence column names the test or page to re-run, so a reader who
doubts a row can check it in one command rather than in an argument. Two rows -
7 and 9 - are judgement calls about how strictly a clause is read, and both say
which clause and both name what would settle them.
