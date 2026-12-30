# Beta readiness: the nine rows and the safety row, read against the tree

<!-- run: 025869c 38fd6a82b9444b3f -->

`docs/RELEASE_BOUNDARY.md` names nine things a `v1.1.0-beta` contains. This page
is those nine rows read against the tree, one line each, with the evidence and
where it was measured. It is a reading, not a decision: the tag is the owner's,
and nothing here is a promise that a row will close on any day.

**What the version number does not mean.** The repository carries `1.0.0`, a real
tag and the workspace version, and it was declared before the project earned it.
Read it as a release that happened, not as a claim: no complete program runs on
this engine yet, the API is not stable, and the alpha warning in `README.md`
applies whatever the number says. The tag stays where it is - deleting it breaks
every pin and every link - and releases from here carry pre-release tags
(`v1.1.0-alpha.1`, `-beta.1`) until M7 closes.

**Three coverage numbers circulate and they answer three different questions.**
They are never interchangeable and never added:

| figure | what it counts | population | when |
| --- | --- | --- | --- |
| **9.18%** | functions **lowered** end to end | 21,142 of **230,306** functions across a twenty-library block of Debian trixie (LLVM, torch, openvdb, rustc and sixteen more) | measured 26 December 2026, `docs/COVERAGE.md`, verified at `4582b14` | <!-- historical -->
| **96.7%** | functions **lowered** | 2,594 of **2,683** in `libc.so.6` | measured 31 December 2026 at `025869c`, the loader's own map |
| **31.0%** | functions **entered and returned, of those that lowered** | 805 of **2,594** in `libc.so.6`, input set `38fd6a82b9444b3f` | measured 31 December 2026 at `025869c` |

The 9.18% is the low one because its population is a twenty-library block of C++
and machine-learning libraries - `libLLVM` alone is 45,170 functions - where the
refusal is dominated by vector and atomic instruction families, not because the
engine lowers nine per cent of a C library. libc lowers 96.7% and returns from 31.0% of what it lowered, on the arguments
the harness gives it. The 2,594 denominator is deliberate: the 89 functions the
translator refuses could never return, so counting them would flatter the failure
rate. Over all 2,683 functions in the library the same 805 returns is 30.0%, and
that is the same number over the wider denominator rather than a second result -
this page uses the narrower one and says which. **A coverage figure without its
population and its input set is not a fact**, which is why each row above carries
both.

**The rows are read against the two axes the measurements actually have**, not
against the one the page assumed. Until 30 December every row from 3 to 8 was
written as though lowering were the bottleneck: the engine could not get a
function into a unit. Measured through the production path on `libc.so.6`, it
can: **2,594 of 2,683 functions lower (96.7%)**, and the decoder's whole debt on
the library is 42 functions across about 30 instruction words. The bottleneck is
what happens after a function lowers. The axis section below states both sides
with their numbers; the row table follows it and each row says which side it
sits on.

Each row gets one verdict - **met**, **met with a caveat**, or **not met** - and
a row that is not met says what would meet it and how far off that is. "Not met"
alone is not something a person can decide on.

## The two axes

`libc.so.6` 2.41-12+deb13u5, `sha256` in `scripts/corpus.lock`, 2,683 functions,
measured at `025869c` through `code_map_for` (the production path) with the
loader's own map, on the harness in `crates/proxy-bridge/examples/run_share.rs`.
The input set is pinned with a hash, `38fd6a82b9444b3f` (set 3, one object per
pointer argument), printed beside the corpus identity, so a later run cannot
change the arguments and call the difference progress. Numbers from the two
earlier sets are not comparable with these and none of them appear below.

**Axis 1 - what the translator refuses: 89 of 2,683 (3.3%).**

| count | cause |
| --- | --- |
| 47 | a call or branch to a target with no body in the map |
| 42 | an unsupported ARM64 instruction, across about 30 distinct words |

This axis is nearly closed and it is not where the work is. 47 is body
coverage, which `code_map_for` answers from the object's own `.eh_frame`; 42 is
the decoder's entire remaining debt on libc. Both are smaller than the figures
this page carried before 31 December - 165 and about 46 at `0729242` - and the <!-- historical -->
reason is the map, not the decoder: the FDE rule and the branch-target rule
changed which bodies exist, and no A/B has been run to split the difference
between them. The `UDF` change moved libc by nothing, which was measured rather
than assumed: lowered and refused were identical before and after it.

**Axis 2 - what the translator produces that cannot execute: 1,789 of the 2,594
that lower (69.0%).**

| count | where the address falls, or what stopped it |
| --- | --- |
| 485 | a guest memory access below the first page |
| 461 | a callee was refused at run time (the same causes as axis 1, reached from inside a function) |
| 449 | the guest raised an exception - an `svc`, which the engine surfaces rather than issues |
| 232 | a guest memory access inside an input region - it began inside an object and ran past its end |
| 90 | a guest memory access at address `0x0` |
| 66 | a guest memory access in none of the regions the guest was given |
| 6 | a guest memory access with no class attached |

805 of the 2,594 return (31.0%). The 232 is new with input set 3 and it is the
honest version of what used to be counted as "in none of the regions": with one
shared region an overrun into unmapped space and an overrun into the next object
were the same event, and 543 of those was an artefact of the layout rather than a
property of the engine.

Every memory fault is classified by arithmetic against the regions the guest was
actually given - the image, the input region, the stack, the thread pointer's
page - so "in none of them" is the only class that can be the engine's, and the
others are the harness's own boundaries made visible. **Those two paragraphs
described input set 2 and its one shared region; set 3 replaced that layout and
the class with it.** What the old page called "in none of them" - 543 addresses -
was measured before the change, and it was not one cause: enlarging the input
region from 4 KiB to 64 KiB moved that count by one, and changing the size
argument from 65,536 to 64 moved 13 functions from faulted to returned, so part
of the class followed the argument set rather than the engine. With one object
per pointer the same reads split into **232** that begin inside a region and run
past its end, and **66** that fall outside every region - which is the honest
size of the class, and 66 is small enough to read one at a time.

**One number changes with a single environment change, and it is the largest
movement measured all evening.** Until `0729242` the harness gave the guest an <!-- historical -->
input region and a thread pointer and did not map the loaded library into the
memory the guest ran against, so every read of a global, of a constant loaded
through the image, or of a GOT slot faulted on an address a real process has
mapped. Mapping the objects into that memory moved **354 functions to 601** with
no translation change at all. Most of what looked like the engine failing was
the harness not giving the guest a process.

## The rows

| # | row | verdict, with every number read at `025869c` on input set `38fd6a82b9444b3f` | evidence | if not met: what meets it, and how far off |
| --- | --- | --- | --- | --- |
| 1 | **M1 relocations** | **met** | `guest::elf::tests::applies_the_four_supported_relocation_types`, `refuses_an_unknown_relocation_type` (naming the type and offset), `refuses_an_unnamed_relocation_without_inventing_a_symbol`; the real object's counts are in [`RELOCATIONS.md`](RELOCATIONS.md) against the `sha256` in `scripts/corpus.lock`: 1,156 of `libc.so.6`'s 1,195 fixups applied, 39 refused by name, and the 39 are the other milestones' (14 `TLS_TPREL64`, 2 `IRELATIVE`, 23 against `ld.so` imports) | - |
| 2 | **M2 symbol binding** | **met** | `guest::elf::binding_tests::refuses_an_import_no_loaded_object_defines` (symbol, offset and soname), the binding tests behind [`SYMBOLS.md`](SYMBOLS.md); `libc.so.6`'s 22 imports are classified there | - |
| 3 | **M3 inter-function calls** | **part met** | the direct call works (`guest::elf::tests::a_function_that_calls_and_returns_runs_through_a_map_from_a_loaded_object`), the PLT stub lowers (`translator::tests::resolves_a_plt_stub_through_its_got_slot`), and `BR`/`BLR` lower and execute on both backends (`tests/indirect_calls_arm64.rs`, qemu-backed). **The depth measurement is done.** Stated so it can be checked: *the smallest depth at which one more level of callees stops reducing the number of functions that never enter at all* - a function that never enters is a lowering gap, and depth is the only thing that can close it. libc, 2,683 functions: never entered **1,620** at depth 0, **1,170** at depth 1, **1,170** at depth 2, so the plateau is **depth 1**. Beside it, as context and not as the criterion: entered and then faulted is 703 / 1,130 / 1,128, which is an execution gap that depth is not expected to fix, and lowering is 1,063 / 1,513 / 1,513. The depth curve is the harness's own units, built from the manifest's symbol rows; it is a different instrument from the loader's map above and the two are never compared | what still separates the row from met: the documented call contract, and the differential suite covering a callee reached both ways. The depth answer is measured, not guessed, and it is one level |
| 4 | **M3b the bitfield family** | **not met** | [`BITFIELD.md`](BITFIELD.md): baseline 1,292 of 9,325 functions lower at `2a7d8c7`, the bitfield row 345 sole and 952 affected. The current corpus census in [`COVERAGE.md`](COVERAGE.md) still lists the bitfield family as a blocker unlocking **576** functions | the remaining bitfield forms, then a re-run of the census with the row at zero sole causes. How far off: the family is still the largest single named blocker in the corpus table, and the pass number is 345 newly translated functions | <!-- historical -->
| 5 | **M4 syscall surface** | **not met** | **449 of libc's 2,683 functions translate and then die at an `svc`** (measured at `025869c` on input set `38fd6a82b9444b3f`, axis 2 above) - not "the syscall surface is missing" but a count of functions that reach the trap. No syscall path exists: the test list carries no syscall test, and the guest's `svc` surfaces as `GuestException` for the caller to answer rather than being mapped and issued | the trap path, the AArch64-to-x86-64 number map, the argument register shuffle, and the error convention; then one fixture per supported number and a refusal that names an unsupported one. How far off: nothing of it is built, and it is the one row with no partial credit in the tree |
| 6 | **M5 TLS, the models the corpus uses** | **not met** | one half exists: `guest::elf::tests::applies_a_tls_tprel64_fixup_as_its_offset_plus_addend`. Neither half of the criterion is met - `libstdc++` does not load with no refused fixup, and no function reads or writes a thread-local through a `TLSDESC` descriptor under the engine | `TLSDESC` (and the initial-exec path) in the loader and the translator, then a differential against qemu for a function that reads and writes a thread-local. How far off: `libstdc++`'s refusal count is the measure, and it is not zero |
| 7 | **M5b ifunc resolvers** | **met with a caveat** | `guest::elf::binding_tests::libc_loads_and_its_ifunc_slots_resolve` - `libc.so.6` loads through the engine and both `IRELATIVE` slots resolve, with the engine's capability word written before the resolvers run ([`IFUNC-SLOTS.md`](IFUNC-SLOTS.md)) | the caveat is the second half of the criterion: a call through **each** of `memchr` and `strlen` compared with qemu, and the ordering fixture whose resolver depends on a relocated pointer. The loading half is done; the call half has one test, not two, and the ordering fixture is described on the page rather than in a test |
| 8 | **M6b the run-share harness** | **not met** (the harness now exists, the corpus share does not) | since `0729242` `crates/proxy-bridge/examples/run_share.rs` reports a per-library share - every function attempted, returned or faulted, matched against the oracle where one ran - with the corpus identity, the input-set hash and the commit. What is missing is the corpus-wide share: `scripts/` has the oracle harnesses and the blocker report, and neither enters functions in a loaded object to count what returned and matched | the harness the criterion describes - control library, every function attempted, per-library and corpus shares with digests and commit. How far off: `barzek-run` enters one function at a time and the corpus-runs milestone used it that way; turning that into a harness is a tool, not an engine change, but it does not exist yet | <!-- historical -->
| 10 | **safety: a guest cannot reach the host** | **not met** | on 30 December a guest `movi vD.2s, #imm` made the translator emit a store to host address `0x8`: `barzek-run <pinned libc> copysignf 1 2` died with SIGSEGV, and the two words alone reproduce it (fixed in `be7a520`). It is the only instance found, not the only one possible - the failure shape is compute an address into a register, clobber it, store through it, and stores written as raw bytes are invisible to a grep | the criterion this row should carry: **no instruction the translator accepts can cause a write outside the guest's address space**, proved per family, or by the child-process runner over the whole corpus with a crash counted as a bucket. How far off: the crash is fixed and no test would have caught it - every existing vector fixture wrote the `Q=1` form, so the `Q=0` path was lowered and never entered. The guard is the runner, and it does not exist yet | <!-- historical -->
| 9 | **the beta demonstration** | **met with a caveat** | `libc.so.6` loads through the engine, and a named function in it that calls another - `jrand48_r` calling `drand48_iterate` - returns what `qemu-aarch64` returns; [`MILESTONE-CORPUS-RUNS.md`](MILESTONE-CORPUS-RUNS.md) records it with the commit | the caveat is the criterion's last clause, "the harness reports it running": the demonstration runs through `barzek-run` and a test, and the harness that would report it is row 8, which is not met. If the demonstration is judged on evidence rather than on the harness, it is met; if the harness is part of it, it inherits row 8 |

## What the table says

**Two rows met, two met with a caveat, six not met.** The caveats are both
harness-shaped: row 9 wants a harness that does not exist, and row 7 wants a
second call and an ordering fixture.

**Read on the two axes, the beta's gate is not blocked where this page used to
say it was.** Lowering is at **96.7%** and its remaining debt is **42
functions**. Execution is where **1,789** functions stop, and the single largest
cause inside that is a callee refused at run time (**461**) - axis 1 reached from
inside a function, not a second problem. The one class that is genuinely the
engine's to answer is whatever survives when the harness's own boundaries are
removed: **232** accesses that begin inside an input region and run past its end,
and **66** that fall outside every region the guest was given. Both are small
enough to read one at a time, which they were not when the class was 543.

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
