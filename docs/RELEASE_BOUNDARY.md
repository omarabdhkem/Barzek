# The release boundary: beta, stable, and out of both

**Written 26 December 2026.** The frame is the owner's, from his own words on
Telegram that day: **the beta is a complete cut of whatever enters it, with nothing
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
| 2 | **M2 symbol binding** | An object that imports a data symbol from a second object loads, and the fixup points at the second object's copy of that symbol. An import no loaded object defines is refused with the symbol name and the soname it wanted, never bound to zero. `libc.so.6`'s imports from `ld.so` are classified and reported. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M2" |
| 3 | **M3 inter-function calls** | A guest function that calls a second function in the same object returns the second function's result, and a call through a PLT stub reaches the bound address. A call to an address outside the loaded image is refused by name. The one-function contract is replaced by a documented call contract, and the differential suite covers a callee reached both ways. **Provisional: see flag (d).** | [`ROADMAP.md`](ROADMAP.md), "v1.1 M3" |
| 4 | **M3b the bitfield family** | At least 345 of the corpus's functions newly translate, function by function, and the report's bitfield row reaches zero sole causes. 345 is the row's sole count after the instrument change of 26 December 2026, restated from 389 by recorded decision. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M3b"; [`BITFIELD.md`](BITFIELD.md) |
| 5 | **M4 syscall surface** | A guest that calls each supported number returns what the host call returns, through the same trap path the translated code uses, with the guest's Linux AArch64 number mapped to the host's Linux x86-64 number, the arguments in the host's registers in the host's order, and the result or negative errno in the guest's `x0`. An unsupported number returns an error naming it and never reaches the host as an accidental call. The supported set is the list on [`CRITERIA.md`](CRITERIA.md), and adding a number is an edit to that page. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M4"; [`CRITERIA.md`](CRITERIA.md), "M4 syscall surface" |
| 6 | **M5 thread-local storage** | `libstdc++` loads with no refused fixup of any type the sequence covers, and a function that reads and writes a thread-local through a `TLSDESC` descriptor returns what `qemu-aarch64` returns for the same inputs; and a guest that reads and writes one through the initial-exec model observes its own value, and the value survives a call boundary. Both halves are required. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M5" |
| 7 | **M5b ifunc resolvers** | `libc.so.6` loads through the engine with no refused fixup of any type the sequence covers, and a call through each of the two ifunc slots, `memchr` and `strlen`, returns what `qemu-aarch64` returns for the same inputs. The ordering rule is proved by a fixture whose resolver's result depends on a relocated pointer. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M5b" |
| 8 | **M6b the run-share harness** | The harness reports as running the control library named in the roadmap, through its own enter-and-compare path, and attempts every function in the pinned corpus that `docs/COVERAGE.md` counts, from the `.deb` files pinned in `scripts/corpus.lock`. It reports per library and for the corpus: functions entered from outside the object, functions that returned and matched `qemu-aarch64`, functions that lowered but were never entered with each one's reason, and the share that ran end to end, with the corpus digests and the commit. A harness that reports zero on its control library fails. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M6b" |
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
| 1 | **M6 register allocation** | The `backend_comparison` translator row improves by a measured margin on the same host and the same fixture, with the differential suite unchanged and the real-code coverage numbers not lower. If the measurement says allocation is not where the gap is, that finding replaces the milestone and the roadmap records it - a negative result that is measured closes M6 as surely as a positive one. |
| 2 | **M7 the beta demonstration re-proved** | The beta's demonstration passes again on the stable's code, with the function still calling at least one other function, so a leaf that calls nothing cannot meet it. |
| 3 | **M7's run share** | The share of functions that run end to end, measured by the harness the beta shipped, on the same corpus the coverage harness uses, with the same definition of "runs end to end". The number is published with its commit, and it is above zero for at least one library. |
| 4 | **the corpus-wide coverage share** | At or above the highest share this repository has recorded at the stable's commit, quoted from `docs/COVERAGE.md` with that commit rather than restated here. |
| 5 | **the defects the beta exposed** | Zero `wrong-result` issues opened between the beta tag and the stable tag are still open, counted at the stable tag commit by someone who is not the person cutting the release. A `wrong-result` issue is the one class the release cannot ship over, because it is the engine answering with a wrong answer rather than refusing. |
| 6 | **whatever the milestone list adds before the stable is cut** | Its own pass criterion is its gate, and it enters the stable only when that criterion is met. An item added after the beta does not lower the beta's rows. |

**What holds between the two tags, and is checkable rather than felt:** nothing the beta
ships may be missing from the stable, and nothing that passed in the beta may regress.
A checkpoint is worth having only if that is true of it, so the beta's rows are the
stable's floor and the stable's list starts from them.

## 3. What is out of both

| # | out of the beta and the stable | why | where the decision is |
| --- | --- | --- | --- |
| 1 | **A vendor ROM, a vendor UI, or running a vendor OS on a PC** | The owner set this aside on 26 December 2026: it is not this project's subject. The engine's Android-facing surface stays as an interface the engine exposes - the bridge contract and what it must do - not as a product path and not as a milestone the project owes. If that work happens, it happens in another project and cites this one. | owner's scope ruling, 26 December 2026 |
| 2 | **Booting a full Android app; ART and JNI** | The roadmap's stated non-goal. | [`ROADMAP.md`](ROADMAP.md), "Non-goal" |
| 3 | **NEON/SVE, atomics, signals** | The same non-goal: they are outside the engine this release is about. | [`ROADMAP.md`](ROADMAP.md), "Non-goal" |
| 4 | **TLS models the corpus does not use** - local-exec's `TLSLE_*` pair, and general-dynamic through a `__tls_get_addr` call rather than a descriptor | They are refused by name rather than mislowered, which is the requirement; implementing them is not in either tag. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M5" |
| 5 | **Relocation types outside the five the sequence covers** | Refused with an error naming the type, the offset and the symbol. A refused type is a stated limit, not a silent gap. | [`CRITERIA.md`](CRITERIA.md), "M1 relocations" |
| 6 | **Syscall numbers outside the supported list** | Refused by name, never reaching the host as an accidental call. Adding one is an edit to [`CRITERIA.md`](CRITERIA.md), which makes the change visible. | [`ROADMAP.md`](ROADMAP.md), "v1.1 M4" |
| 7 | **Publishing the paper, and any submission under the owner's name** | Not a release item and not delegated: the release is cut in this repository, and publication outside it happens on the owner's own word. | owner's delegation, 26 December 2026 |

**A refused item is not a dropped item.** Everything in this table is either refused at
runtime with a name, or out of the project by a recorded decision. What the frame
forbids is the third case: something that was in the plan, stopped being mentioned, and
was never decided either way.

## 4. Where the current documents conflict with this frame

These are flagged, not re-cut. Each one needs a decision from the owner or a
documentation edit that has not been made yet.

**(a) M1's criterion in `ROADMAP.md` still names `loadLibrary`, and cannot be signed.**
`loadLibrary` is a member of `NativeBridgeItf`, the Android entry point this bridge
implements; an engine-side criterion that names it can only be signed by running under
ART, which is the consumer's milestone and not M1's. [`CRITERIA.md`](CRITERIA.md)
rewrites the criterion in engine terms (`LoadedLibrary::load`, `apply_relr_table`, the
relocation pass) and says that changing the roadmap row is a separate edit. That edit
has not happened, so the beta gate as the roadmap words it cannot close.

**(b) M1's refusal path does not name the symbol, so the rewritten criterion is not met
by the code today.** The refusal at `crates/proxy-bridge/src/elf.rs:800-813` names the
type and the offset but not the symbol. Closing it is a small code change plus tests -
carrying the symbol index through to the refusal - and it belongs to M1's own scope, not
to M2 or M5, which own the three groups of refusals themselves.

**(c) M4's criterion defers its supported set to a contract that has no syscall list.**
`docs/NATIVE_BRIDGE_CONTRACT.md` does not contain one, so the sentence "the supported set
is listed in the contract" points at nothing. [`CRITERIA.md`](CRITERIA.md) says the set
lives on that page instead, and that the roadmap row is still unedited. Until it is, M4's
gate cannot be read as written.

**(d) M3 is provisional until the depth measurement lands.** A provisional milestone
inside a "complete cut" is the one contradiction this document cannot resolve by itself.
Either the beta moves with the measurement, or M3 leaves the beta and the demonstration
in row 9 changes with it, because a function that calls another function is exactly what
M3 exists to make work. That choice is the owner's, and it is the only item in the beta
list whose gate is not yet fixed.

**(e) M6b's gate grows with the corpus.** Its criterion attempts every function in the
pinned corpus, and the corpus is being widened. That is consistent with "nothing
half-built" - the harness either attempts the whole pinned list or it does not pass - but
it means the beta's harness gate is sized by the corpus at the tag, not by the corpus
today.
