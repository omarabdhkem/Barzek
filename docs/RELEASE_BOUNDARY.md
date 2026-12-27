# The release boundary: beta, stable, and out of both

**The frame is the owner's, from his own words:** **the beta is a complete cut of whatever enters it, with nothing
inside it half-built; the stable is bigger than the beta and stable, not merely
working; everything in the plan closes, and nothing is dropped silently.**

This page exists so that boundary is a document rather than an argument. It states
three lists by name: what ships in the beta with the gate each item must pass, what
the stable adds on top with what "stable" means for each item concretely, and what is
out of both with the decision that put it out.

**It is not a schedule.** There is no date in it, and nothing in it promises that the
stable lands on any particular day.

**It does not invent criteria.** Every gate below is quoted or paraphrased from the
document that already owns it - [`ROADMAP.md`](ROADMAP.md) for the milestone pass
criteria and the "One release, two tags" table, [`CRITERIA.md`](CRITERIA.md) for the
two criteria that were rewritten because they could not be checked as written. Where
a current criterion contradicts this frame, the last section says so and flags it
instead of re-cutting the milestone.

## 1. What ships in `v1.1.0-beta`

The beta is one release with a checkpoint in it: the work below comes out as
`v1.1.0-beta`, and `v1.1.0` follows. Nothing in this list may be partly built at the
tag. The gate for each item is that item's own pass criterion, met, with evidence.

| # | item | the gate it has to pass | where the gate lives |
| --- | --- | --- | --- |
| 1 | **M1 relocations** | An `ET_DYN` object whose `.rela.dyn` and `.relr.dyn` use only `ABS64`, `GLOB_DAT`, `JUMP_SLOT`, `RELATIVE` and the packed `RELR` table maps through `LoadedLibrary::load`, and every relocated word holds the guest address its type says it should. Every unsupported type is refused with an error naming the type, the offset **and the symbol**. A fixture per applied type, plus one real object from the corpus with its applied and refused counts published against its `sha256` in `scripts/corpus.lock`. | [`CRITERIA.md`](CRITERIA.md), "M1 relocations" |
| 2 | **M2 symbol binding** | An object that imports a data symbol from a second object loads, and the fixup points at the second object's copy of that symbol. An import that no loaded object defines is refused with the symbol name and the soname it wanted, never bound to zero. The synthetic fixture covers both, and `libc.so.6`'s 22 imports are classified and reported. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M2" |
| 3 | **M3 inter-function calls** | A guest function that calls a second function in the same object returns the second function's result, and a call through a PLT stub reaches the bound address. A call to an address outside the loaded image is refused by name. The one-function contract is replaced by a documented call contract, and the differential suite covers a callee reached both ways. The depth criterion that contract must satisfy is fixed by the depth measurement, and the beta waits for that measurement rather than shipping a call contract whose depth was guessed: see the decision in section 5. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M3" |
| 4 | **M3b the bitfield family** | At least 345 of the corpus's functions newly translate, function by function, and the report's bitfield row reaches zero sole causes. 345 is the row's sole count after the instrument change, restated from 389 by recorded decision. **No function that translated at the branch point may stop translating.** | [`ROADMAP.md`](ROADMAP.md), "v1.1 M3b"; [`BITFIELD.md`](BITFIELD.md) |
| 5 | **M4 syscall surface** | A guest that calls each supported number returns what the host call returns, through the same trap path the translated code uses, with the guest's Linux AArch64 number mapped to the host's Linux x86-64 number, the arguments in the host's registers in the host's order, and the result or negative errno in the guest's `x0`. An unsupported number returns an error naming it and never reaches the host as an accidental call. The supported set is the list on [`CRITERIA.md`](CRITERIA.md), and adding a number is an edit to that page. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M4"; [`CRITERIA.md`](CRITERIA.md), "M4 syscall surface" |
| 6 | **M5 thread-local storage** | `libstdc++` loads with no refused fixup of any type the sequence covers, and a function that reads and writes a thread-local through a `TLSDESC` descriptor returns what `qemu-aarch64` returns for the same inputs; and a guest that reads and writes one through the initial-exec model observes its own value, and the value survives a call boundary. Both halves are required. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M5" |
| 7 | **M5b ifunc resolvers** | `libc.so.6` loads through the engine with no refused fixup of any type the sequence covers, and a call through each of the two ifunc slots, `memchr` and `strlen`, returns what `qemu-aarch64` returns for the same inputs. The ordering rule is proved by a fixture whose resolver's result depends on a relocated pointer. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M5b" |
| 8 | **M6b the run-share harness** | The harness reports as running the control library named in the roadmap, through its own enter-and-compare path, and attempts every function in the pinned corpus that `docs/COVERAGE.md` counts, from the `.deb` files pinned in `scripts/corpus.lock`. It reports per library and for the corpus: functions entered from outside the object, functions that returned and matched `qemu-aarch64`, functions that lowered but were never entered with each one's reason, and the share that ran end to end, with the corpus digests and the commit. A harness that reports zero on its control library fails, whatever it says about the corpus, and a reported share above the same commit's translate share in `docs/COVERAGE.md` is a harness bug, not a result, and also fails the milestone; the share itself is published, not compared with a threshold fixed in advance. The gate is measured against `scripts/corpus.lock`, the lock the criterion names. `scripts/corpus-2.lock` exists for the widened corpus and does not move this gate until the criterion itself names it. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M6b" |
| 9 | **the beta demonstration** | `libc.so.6` loads through the engine, a named function in it that calls at least one other function returns what `qemu-aarch64` returns, and the harness reports it running. Evidence, not elapsed time. | [`ROADMAP.md`](ROADMAP.md), "One release, two tags" |

**The beta's rule, in one sentence:** every row above passes its own criterion at the
tag, and the demonstration in row 9 runs end to end on the code that is tagged. A row
that is partly built does not ship as a row; it either closes or it leaves the beta by
the same decision that would put it in.

## 2. What the stable adds on top of the beta

`v1.1.0` contains the beta, plus the milestones that land after it, plus the defects
the beta exposed, fixed. "Stable" is not a word here: each item below says what it
means for that item.

| # | the stable adds | what "stable" means for it |
| --- | --- | --- |
| 1 | **M6 register allocation** | The criterion is the one `docs/ROADMAP.md`'s M6 section states: a fixed mapping of the six registers this engine can pin, measured on a workload that is not the five-instruction fixture, published as instructions and time at one head with the command, with the differential suite unchanged and the real-code coverage numbers not lower. The fixture is not the measure - #174 cut the stream by 53.2% there and moved nothing measurable. If the measurement says allocation is not where the gap is, or the win is inside the 1.0x to 1.6x band's noise, that finding replaces the milestone and the roadmap records it - a negative result that is measured closes M6 as surely as a positive one. |
| 2 | **M7 the beta demonstration re-proved** | The beta's demonstration passes again on the stable's code, with the function still calling at least one other function, so a leaf that calls nothing cannot meet it. |
| 3 | **M7's run share** | The share of functions that run end to end, measured from the pinned corpus, by the harness the beta shipped, on the same corpus the coverage harness uses, with the same definition of "runs end to end" that `docs/COVERAGE.md` uses today - which is where that definition lives, and it is quoted from there rather than restated here. The number is published with its commit, and it is above zero for at least one library. |
| 4 | **the corpus-wide coverage share** | At or above the highest the roadmap has recorded, in the roadmap's own unit and read from the roadmap's own table: functions of the corpus that translate, as a count and as a share of the corpus. `docs/ROADMAP.md`'s "The floor that shipping already guarantees" section states that floor as **5,008 of 9,325 functions, 53.7%**, and the gate is that figure or above at the stable's commit. The pointer is to that section, not to `docs/COVERAGE.md`, which records several measurements in different units - a function share, an instruction share and a per-library split - so a pointer to the file without a section can be read as 13.9% instead of 53.7%. The floor rises with that section's table: whatever it reads at the stable's commit is the number the tag has to meet. |
| 5 | **the defects the beta exposed** | Zero `wrong-result` issues opened between the beta tag and the stable tag are still open, counted at the stable tag commit by someone who is not the person cutting the release. A `wrong-result` issue is the one class the release cannot ship over, because it is the engine answering with a wrong answer rather than refusing. |
| 6 | **whatever the milestone list adds before the stable is cut** | Its own pass criterion is its gate, and it enters the stable only when that criterion is met. An item added after the beta does not lower the beta's rows. |

**What holds between the two tags, and is checkable rather than felt:** nothing the beta
ships may be missing from the stable, and nothing that passed in the beta may regress.
A checkpoint is worth having only if that is true of it, so the beta's rows are the
stable's floor and the stable's list starts from them.

## 3. What is out of both

| # | out of the beta and the stable | why | where the decision is |
| --- | --- | --- | --- |
| 1 | **A vendor ROM, a vendor UI, or running a vendor OS on a PC** | The owner set this aside: it is not this project's subject. The engine's Android-facing surface stays as an interface the engine exposes - the bridge contract and what it must do - not as a product path and not as a milestone the project owes. If that work happens, it happens in another project and cites this one. | the ruling and its reasons are recorded in [`RESTRUCTURING.md`](RESTRUCTURING.md), which lands before this page cites it |
| 2 | **Booting a full Android app; ART and JNI** | The roadmap's stated non-goal. | [`ROADMAP.md`](ROADMAP.md), "Non-goal" |
| 3 | **NEON/SVE, atomics, signals** | The same non-goal: they are outside the engine this release is about. | [`ROADMAP.md`](ROADMAP.md), "Non-goal" |
| 4 | **TLS models the corpus does not use** - local-exec's `TLSLE_*` pair, and general-dynamic through a `__tls_get_addr` call rather than a descriptor | They are refused by name rather than mislowered, which is the requirement; implementing them is not in either tag. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M5" |
| 5 | **Relocation types outside the five the sequence covers** | Refused with an error naming the type, the offset and the symbol, which is what the loader does since #137 merged at `d107d53`; flag (b) below records that gap and how it closed. A refused type is a stated limit, not a silent gap. | [`CRITERIA.md`](CRITERIA.md), "M1 relocations" |
| 6 | **Syscall numbers outside the supported list** | Refused by name, never reaching the host as an accidental call. Adding one is an edit to [`CRITERIA.md`](CRITERIA.md), which makes the change visible. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M4" |
| 7 | **Publishing the paper, and any submission under the owner's name** | Not a release item, and no longer an open question: the owner decided on 26 December 2026 that the paper is not submitted anywhere and that no venue is planned, and it is an internal design record. Cutting a release here is not publishing outside the project: on a `v*` tag `release-artifacts.yml` creates the release page if it does not exist, retitles it `Barzek <tag>` if it does, and uploads the assets, and that is what a release is in this repository. | `docs/DECISIONS.md` row 49, and [`CLAIMS.md`](CLAIMS.md), the delegated-signature paragraph: "no delegation covers publishing, because there is no publication to cover" |

**A refused item is not a dropped item.** Everything in this table is either refused at
runtime with a name, or out of the project by a recorded decision. What the frame
forbids is the third case: something that was in the plan, stopped being mentioned, and
was never decided either way.

## 4. Where the current documents conflicted with this frame

Each item below was a disagreement between this document and one that already existed.
Three are now closed - two by editing the stale document and one by the code change it
needed - one is closed by a decision, and one stands as written.

**(a) M1's criterion named `loadLibrary`, and could not be signed. Closed.**
`loadLibrary` is a member of `NativeBridgeItf`, the Android entry point this bridge
implements; an engine-side criterion that named it could only be signed by running under
ART, which is the bridge interface's milestone and not M1's. `docs/ROADMAP.md`'s M1 row was the
stale document - [`CRITERIA.md`](CRITERIA.md) had already restated the criterion in engine
terms (`LoadedLibrary::load`, `apply_relr_table`, the relocation pass) and said the row was
a separate edit. That edit is now made: the row states the engine-side criterion, and the
paragraph under it records what the previous wording was and why it changed.

**(b) M1's refusal path did not name the symbol, so the restated criterion was not met by
the code. Closed in #137, merged at `d107d53`.** The refusals now carry the symbol through
`relocation_symbol_name`, in all three paths a well-formed object can reach - the
`TLS_TPREL64` arm, the `IRELATIVE` arm and the generic unknown-type fallthrough, all in
`crates/proxy-bridge/src/elf.rs` - and symbol index 0 is reported as
`<none>` rather than omitted, so every refusal says what it had. It was M1's own scope, not
M2's or M5's, which own the three groups of refusals themselves. Row 1 of the beta can now
pass on its refusal half.

**(c) M4's criterion deferred its supported set to a contract that had no syscall list.
Closed.** The contract had no such list, so the sentence "the supported set is listed in
the contract" pointed at nothing, and the set lived on [`CRITERIA.md`](CRITERIA.md)
instead - two homes for one set, and a criterion that could be signed against the wrong
one. Section 11 of `docs/NATIVE_BRIDGE_CONTRACT.md` now carries the list and the ABI
requirements, the roadmap's M4 row points at it, and `CRITERIA.md` cites it rather than
carrying a second copy.

**(d) M3's gate is the depth criterion, and the measurement is what fixes it. Decided.**
`docs/AUTONOMY.md` records M3 as "part landed, not met", which is a status the document
carries; nothing in `docs/` calls M3 provisional, and the word belongs to M4's syscall
list, which is explicitly so. What the beta needs from M3 is a gate rather than a status:
the call contract has to reach a depth the corpus needs, that depth is fixed by the
measurement, and the beta waits for the measurement rather than shipping a call contract
whose depth was guessed. Recorded in section 5.

**(e) M6b's gate grows with the corpus. Stands as written.** Its criterion attempts every
function in the pinned corpus, and the corpus is being widened. That is consistent with
"nothing half-built" - the harness either attempts the whole pinned list or it does not
pass - but it means the beta's harness gate is sized by the corpus at the tag, not by the
corpus today.

## 5. Decisions recorded

**(1) M3 stays in the beta, and its gate is the depth criterion the measurement fixes.**
Decided on the owner's frame that nothing in the beta is half-built, and on the fact that
the beta's demonstration - a function that calls another function and returns what
`qemu-aarch64` returns - is M3's own subject. So M3 keeps its place in the beta, and what
is settled here is its gate: the call contract must reach the depth the corpus needs, that
depth is fixed by the measurement, and the roadmap's M3 row is amended to state it before
the beta is tagged. The measurement's result is neither restated nor predicted here; the
decision is that its outcome settles the criterion, and the beta waits for it.

## 6. What was never decided

The frame forbids one case: something that was in the plan, stopped being mentioned, and
was never decided either way. This section is the audit for it, and it is not empty.

**M3's depth criterion is stated; the measurement that fixes it is not recorded.** The
roadmap's M3 row states a behavioural criterion - a call returns the callee's result, a PLT
stub reaches the bound address, a call outside the image is refused by name, the call
contract is documented - and it says nothing about the depth the contract must reach. The criterion itself is stated,
in [`RESTRUCTURING.md`](RESTRUCTURING.md) at :71-73 and three times on this page, and the
paper's outline lists "the depth table at 0, 1, 2" among the results tables it is to carry.
What exists nowhere is the measurement: its method, its command and its result. `docs/ROADMAP.md`
and `docs/CRITERIA.md` do not mention the criterion at all, and `docs/CALLS.md`'s two uses of
"depth" are a step-budget counter, not this. So the one gate that section 5 says the beta
waits on is, today, a measurement whose depths appear in an outline and whose method, command
and result appear nowhere. That is the item this section exists to surface, and it closes when the
measurement is defined and recorded the way the greedy run was - commit, command, machine,
and the base at every step.

**How this was checked, so the emptiness of the rest is worth something.** Every milestone
named anywhere in `docs/ROADMAP.md` was listed and matched to a status: M1, M2, M3, M3b,
M4, M5, M5b, M6, M6b and M7 each appear in the v1.1 status table with a state, and M1
through M6 plus M4b appear in the shipped table. The older plan's milestones are all
accounted for. The corpus work that was never a plan milestone (`v0.6.0` to `v0.9.0`) is
labelled as coverage work rather than as a milestone, so nothing there was dropped. What
remains unassigned is the depth criterion above, and the audit found nothing else in the
roadmap that was promised, mentioned once and then never decided.
