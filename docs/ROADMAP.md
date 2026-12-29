# Roadmap

**This page carries no single date, and that is deliberate.** It was written as a
plan before the work started, and it now records what actually shipped, in which
tag and with which merge commit. Each decision on it names the date it was taken.
A page that holds decisions from more than one day has no one date, and a date at
the top would vouch for every row written after it. Where the prose and the
release map disagree, the map wins.

**Goal:** the core of this repository becomes an ARM64 → x86_64 binary
translator. The interpreter built in v0.4 stays, but only as the correctness
oracle that every translated instruction is checked against.

**Non-goal:** nothing here makes a full Android app boot. NEON/SVE, atomics,
signals, ART and JNI stay out of scope. Relocations and thread-local storage
were out of scope through v1.0.0 and are the first two milestones of v1.1,
because a real library does not load without them.

## What Barzek is

Barzek is a general-purpose AArch64 to x86_64 binary translation engine.
`translation-core` is the engine, and it must not depend on Android or
NativeBridge concepts: it is meant to be usable as a library on its own, in a
program that has never heard of ART. `proxy-bridge` is one integration on top of
it, the Android `NativeBridgeItf` consumer. Android is the first consumer of the
engine, not its definition.

That is the intent. The rest of this section is the check, because a sentence
about what the code does not depend on is a claim about the code.

### Does the engine depend on Android today?

Audited on `5474966` with `rg -i 'nativebridge|native_bridge|android|\bART\b|jni|shorty|proxy_bridge|proxy-bridge'` over `crates/translation-core`.

**In `src/`, the runtime code: no Android types, no NativeBridge types, no
`proxy_bridge` import.** One doc comment is written in bridge terms and should
not be:

- `src/backend.rs:84-86`, on the `TranslationBackend` trait: "Implementations
  must be usable from multiple threads at once: the `NativeBridge` may translate
  trampolines concurrently." The requirement is real; naming the bridge as its
  reason is what makes the engine look Android-shaped. It should say what the
  engine requires (concurrent translation) and leave the bridge out.

**Outside `src/`, three places still carry the bridge into the crate:**

- `Cargo.toml` has a **dev-dependency on `proxy-bridge`**, for the benchmarks.
  It is dev-only and Cargo permits the cycle because benchmarks are a separate
  target, but it means `cargo test -p translation-core` and every bench build
  compile the Android integration.
- `benches/translation_bench.rs` has a `cold-start-native-bridge` group that
  drives `proxy_bridge::native_bridge` with a `shorty` C string, and
  `benches/backend_comparison.rs` imports
  `proxy_bridge::abi_bridge::create_translated_trampoline`. Both measure the
  engine through the integration rather than through the engine's own API.
- `tests/elf_safety_stress.rs` documents its fixtures as validating "the way an
  Android NativeBridge ELF loader would", and `tests/differential.rs:24` points
  at `crates/proxy-bridge/tests/e2e_v04_algorithms.rs` as the source of its
  fixture bodies. Comments only, but they describe the engine's tests in
  Android terms.

**One assumption that is not Android but is worth naming:** the persistent cache
is keyed by `ElfDigest`, an ELF content hash. That is a statement about the input
format, not about Android, and it stays true for any ELF producer.

So the honest sentence today is: the engine's library code has no Android
dependency, and its tests and benchmarks do, through one dev-dependency. Making
the stronger claim true means moving the bridge-specific benchmarks into
`proxy-bridge` and rewording the trait comment.

### Milestones under this framing: a proposal, not an edit

The pass criteria in the v1.1 section are unchanged in this pull request. This is
what I would change, and why:

| Milestone | Under the engine framing |
| --- | --- |
| M1 relocations | **Applied.** The criterion said "loads through `loadLibrary`", a NativeBridge name; it now names `LoadedLibrary::load`, the engine's own API, and the restatement is recorded in the M1 section below. |
| M2 symbol binding | Unchanged. `DT_NEEDED` and sonames are ELF, not Android, and M2's criterion never named `loadLibrary`. |
| M3 inter-function calls | Unchanged. A PLT stub is an ELF/AArch64 construct. |
| M4 syscall surface | **Changes meaning.** It was written as "what a library actually calls", chosen while looking at an Android libc. Under the engine framing the guest ABI is Linux AArch64 and the host ABI is Linux x86_64, and the criterion should say which ABI it is translating between rather than which library motivated it. Android's syscall numbers are a different table and would be a separate consumer concern. |
| M5 TLS | Unchanged in meaning, and now covers both models the corpus uses. The TLS models are AArch64/Linux, not Android. |
| M6 register allocation | **Changes meaning.** The criterion was a measured margin with no band to read it against; it now names the band (1.0x to 1.6x from `docs/AUTONOMY.md`), the workload (not the fixture), and what a null result does. The 3x to 3.5x prediction is withdrawn. |
| M7 a real library runs unmodified | **Changes meaning, and is the one that needs a decision.** Its library comes from the Debian corpus, which is already Linux rather than Android, so the criterion survives; but the sentence "a real aarch64 library" should name a Linux AArch64 library explicitly, and the Android demonstration should be a separate, later statement about `proxy-bridge`. Otherwise passing M7 reads as an Android claim it is not making. |

Two additions I would propose with it, both small:

1. **An engine-only example** in `translation-core`: translate and run one
   function through the engine's public API with no `proxy-bridge` in the
   dependency graph. That is the claim "usable as a library" made runnable, and
   it is what makes the dev-dependency removable rather than merely noted.
2. **A stated non-goal** in this section: the engine translates AArch64 to
   x86_64 and nothing else. No ARM32, no x86_64-to-AArch64, no other host.

## Ground rules

1. No instruction enters the translator without a differential test against
   the interpreter. If the interpreter does not implement it yet, implement
   it there first.
2. An unsupported instruction is an explicit `TranslationError`. Never a
   silent fallback, never a partial translation.
3. Keep the invariants: W^X executable memory, bounded execution steps, guest
   memory is virtual and never a host pointer.
4. Every milestone ends with `cargo test --workspace` green and a one-line
   note in `docs/NATIVE_BRIDGE_CONTRACT.md` if the contract changed.

## Where the project is

Every milestone in the original plan has shipped, M4b last: its corpus against
the interpreter and the translator in `v0.10.0`, and its adjudication against an
independent emulator in `v1.0.0`. The releases after `v0.5.0-alpha` were decoder
and lowering coverage, not plan milestones: they came from what the libc survey
and the differential fixtures showed missing.

The differential suite no longer rejects a fixture by name: the register forms
of `LSL` and `LSR` landed in `v0.9.0`, and the test that used to name `hash-mix`
now asserts the rejection list is empty. What the suite still cannot reach is
the thing no amount of lowering covers: a real library that needs relocations,
system calls and thread-local storage before its first instruction runs.

## Release map

| Tag | Tag commit | What shipped |
| --- | --- | --- |
| `v0.5.0-alpha` | `e232c2c` | M1 (`f47ca10`, PR #21), M2 (PR #23), M3 (PR #29), M4 (`60a044e`, PR #37), M5 (`fbb756f`, PR #38), M6 (`1757df0`, PR #40) |
| `v0.6.0-alpha` | `f1e3d0a` | decoder coverage to 84.9% of an aarch64 libc (PR #44), translated blocks stop at the first memory fault (PR #45), README matches the code (PR #46) |
| `v0.7.0` | `063f756` | `EXTR` encoded with the `SHRD` immediate form, `ADRP` lowered (PR #54) |
| `v0.8.0` | `f0b0c4d` | register-offset loads and stores (PR #55) |
| `v0.9.0` | `5ae0651` | variable shifts; the last explicit rejection goes green (PR #56) |
| `v0.10.0` | `8d4929b` | M4b part one: the randomized corpus against the interpreter and the translator, in the differential CI job (PR #57) |
| `v1.0.0` | `343a3ef` | M4b part two: the same corpus adjudicated against qemu-aarch64 in CI (PR #58); the first complete release, measurements re-taken and host-labelled |

Two facts this table exists to correct:

- **M1 through M6 all landed before `v0.5.0-alpha`.** `git describe --contains`
  puts M4 at `v0.5.0-alpha-6`, M5 at `-5` and M6 at `-3`. The earlier version
  of this page described M3, M4 and M5 as future work while all three were
  already on `main`, which is how a reader ends up believing the project is
  four milestones behind where it actually is.
- **v0.6, v0.7 and v0.8 are not plan milestones.** They are coverage work.
  Nothing in the plan named them, and nothing in them changed the plan.

## v1.1: from a subset to a real library

Ten milestones, in this order, and they are the floor of v1.1 rather than the whole
of it. The owner's instruction is that a release should carry one large shift and
many things, and that the way to get there is fewer releases with more inside
each: so v1.1 keeps growing past this list until he says ship. The ten below are
the work that is already specified; the sections after M7 say how the list
continues and what has to be true before the stable goes out.

The ten ship inside one release with a checkpoint: a beta through M6b, and a
stable when everything the release has taken on is done. The beta is not the end
of the work and it is not most of it; it is the point where the thing can be
broken by people other than us while the release is still open. The loader work
sits at the front, where a
library's first instruction depends on it; the instrument the stable's gate rests
on is built as soon as every mechanism it needs exists, so that the milestones
after it are read through it; and the real-library gate closes the ten.

One milestone was added after a review of this plan, and the reason is worth
keeping: binding a symbol is useless if nothing can call it. On AArch64 a call to
an imported function goes through a PLT stub (`adrp`, `ldr`, `br x16`), which
needs `BR`, and a `BL` to a sibling function leaves the body. The one-function
contract refuses both, so M2 alone would bind a symbol and leave it unreachable,
and a release gate that accepted a leaf function would prove very little.

**The old figures this page used to quote come from `0a46ada`, and the current ones from
`2a7d8c7`.** At `0a46ada`, `docs/COVERAGE.md` carried the whole pre-instrument greedy table:
step 4 at +576 (running share 6,830 of 9,325) and step 10 at +185 (8,589 of 9,325).
`2efd9a6` replaced that table with the instrument that offers each function to the translator
twice, and the current table at `2a7d8c7` has step 3 at 5,814, step 4 at +576 and step 6 at
+383.

Both figures this page used to cite were the right document at the wrong commit, and neither
is quoted here as current. The +576 is the bitfield marginal in both runs, so the marginal
survives the instrument change; what moved is the base it is added to, 6,254 at `0a46ada`
against 5,814 at `2a7d8c7`, and the two runs disagree from their first step (3,484 against
3,121). The current figures are the record in `docs/COVERAGE.md` at `2a7d8c7` from the run
recorded at `65e426d`, which ran the tree at `defba0a`; the pre-instrument base is produced by
no step of that run and the record cannot be reproduced from the tree at `5474966`; and the
cause of the difference is not established by that record; a run of the old tree at `0a46ada` over the same corpus, recorded
as the current one is, would settle it. No greedy marginal is used on
this page as the reason for the order, M3b is justified in `sole`, and the 6,830 the old run
printed is withdrawn with the base it stands on.

A second milestone was added on **26 December 2026**, and the owner took that
decision: the bitfield family (`SBFM`/`UBFM`/`BFM` and the aliases built on them)
goes in as **M3b, before M4**, because the census attributes **345 functions solely to the
bitfield family against 168 solely to the syscall surface** (`docs/COVERAGE.md` at
`2a7d8c7`). The argument is made in `sole`, not in the greedy order: a greedy marginal
depends on the order it is computed in, so it cannot be the reason for that order. Nothing in
this plan named a decoder-coverage milestone; the numbers did, and the owner
decided the numbers win. Its specification is [`BITFIELD.md`](BITFIELD.md) and
its pass number is 345 newly translated functions, restated from 389 when the
coverage instrument changed on 26 December 2026; the restatement and its arithmetic
are recorded at M3b's criterion below. He also settled what the
release is for, and it is not a comparison with the releases before it: the point
is what the project does, and the shift it makes. The sections after the
milestone table are that shift as a number, and the floor that shipping
guarantees.

A third entry was added on the same day, and it is not a new requirement. M7's
criterion already required the share of functions that run end to end, and
nothing in this plan said where the harness that measures it gets built. It is
now **M6b**, between M5 and M6, because an instrument is worth most before the
last things it has to measure: placed there, register allocation and the
real-library gate are both read through it, and its own bugs surface while the
engine is small enough to tell whose fault a failure is.

A fourth was added on 26 December 2026, and the owner took this decision too:
`IRELATIVE`, as **M5b**, after M5 and before M6b. It is not a preference, it is the
corpus: every library in the pinned corpus imports from libc, libc carries two
`IRELATIVE` fixups, and the beta's gate names a library that loads. M5 has to come
first because the resolver is translated code and needs the TLS model; M6b has to
come after because it enters functions inside a loaded object and nothing loads
until this lands.

| Milestone | State | Evidence |
| --- | --- | --- |
| M1 relocations | **landed** in `d70652b` | 1,156 of `libc.so.6`'s 1,195 fixups apply; 39 are refused, each naming its type and offset: 14 `TLS_TPREL64` (M5), 2 `IRELATIVE` (M5b), 23 against the 22 symbols it imports from `ld.so` (M2). `RELOCATIONS.md` was published as 1,179 applied with the same 23 listed as refused, which summed to 1,218; that record is corrected to 1,156 applied and 39 refused in #98, and the split above is the one it now carries |
| M2 symbol binding | **landed** in `41db9b1` | an import binds to the defining object's copy, `DT_NEEDED` dependencies are loaded by soname from one directory, and an import nothing defines is refused with the symbol and the offset, and the soname when the version-need table names one; `libc.so.6`'s 22 imports are classified and reported. See [`SYMBOLS.md`](SYMBOLS.md) |
| M3 inter-function calls | **part landed**, `c554253` | the call mechanism and the direct branch landed in #164 (`c554253`); by its own done-when the milestone is not met - the instrument now sees it, and the indirect remainder is unbuilt, which is step 3 of `docs/CALLS.md` and issue #178 |
| M3b bitfield family | **specified** in #94, not started | [`BITFIELD.md`](BITFIELD.md); pass number 345 newly translated functions, restated from 389, floor fixed before the work |
| M4 syscall surface | not started | |
| M5 TLS, the models the corpus uses | not started | [`TLS.md`](TLS.md); initial-exec and `TLSDESC`; both, or `libstdc++` cannot load |
| M5b ifunc resolvers | not started | owner's decision, 26 December 2026; the beta's library cannot load without it |
| M6b the run-share harness | not started | required before M6; the number it produces is the stable's gate |
| M6 register allocation | not started | the 3x to 3.5x prediction is withdrawn; the stream measurement at `ebf8818` and the shape change in #174 (`f39cca9`) are in the M6 section |
| M7 a real library runs unmodified | not started | |

### One release, two tags: `v1.1.0-beta`, then `v1.1.0`

v1.1 is not a trail of small tags, and it is not two releases either: it is one
large release with a checkpoint in it. What is being built now comes out as
`v1.1.0-beta`, and `v1.1.0` follows it. Both names are the owner's, and both are
valid semver: one is a pre-release of the other. The beta does not close the
release; it is where the thing can be broken by people other than us while the
release is still open, and the list of milestones continues past both tags.

| release | tag | contains | gate |
| --- | --- | --- | --- |
| beta | `v1.1.0-beta` | M1 relocations, M2 symbol binding, M3 inter-function calls, M3b the bitfield family, M4 syscall surface, M5 TLS (initial-exec and `TLSDESC`), M5b ifunc resolvers, M6b the run-share harness | every one of those milestones' pass conditions met, and one real library doing one real thing: `libc.so.6` loads through the engine, a named function in it that calls another returns what `qemu-aarch64` returns, and the harness reports it running. Evidence, not elapsed time |
| stable | `v1.1.0` | the beta, plus every milestone that lands after it: M6 and M7 today, and whatever the list adds before the stable is cut | the level in "What large means", met at the stable tag: the beta's evidence re-proved; every milestone in the release meeting its own criterion, including the ones added after the ten; the coverage share at or above the highest this page has recorded; the run share published with its commit and above zero for at least one library; and zero `wrong-result` issues opened between the beta tag and the stable tag still open, counted at the stable tag commit by someone who is not the person cutting the release |

**The split has a meaning, not a date.** The beta is the release that shows the
thing works at all: the engine loads a real library, enters a real function in
it, and the harness can see it happen. The stable is the main release: the beta
plus the milestones that land after it, plus the defects the beta exposed, fixed,
and the corpus-wide number measured by the instrument the beta shipped. One
library working at the beta; the share of everything at the stable, on more
engine than the beta had.

**The stable is the beta plus what lands after it, plus the fixes.** The beta is a
checkpoint, not a smaller product: it is where the release can be broken by
someone other than us while it is still open. The stable is the beta plus the
milestones that land after it, plus the defects the beta exposed, fixed. So the
stable has capability the beta does not, and by the time it ships this page will
have to say which: that list is the rows added after this one, and it grows.

What holds between them, and is checkable rather than felt: nothing the beta
ships may be missing from the stable, and nothing that passed in the beta may
regress. A checkpoint is worth having only if that is true of it.

**What exists for that gate, and what does not.** The qemu adjudication in
`scripts/oracle-harness.py` runs fixture *bodies*: it builds a static aarch64 ELF
from words, with no loader entry, no `PT_DYNAMIC` and no `dlopen`, so it cannot
enter a function inside a loaded object on either side. What the stable needs is a
pair of harnesses that can: one that loads a real object through the engine and
calls a named function in it, and one that runs the same function under
`qemu-aarch64` from a program linked against the same library. The pinned corpus
and the qemu toolchain are in the repository; the harnesses are the work, they
are M6b in the sequence above, and they are part of the shift rather than
paperwork around it.

**What the beta's named library is: `libc.so.6`, once M5b lands.** Counted with
`readelf -rW` over the five `.deb` files pinned in `scripts/corpus.lock`, on
26 December 2026:

| library | fixups the sequence covers | fixups no milestone assigns | imports from libc |
| --- | --- | --- | --- |
| `libc.so.6` | 1,094 `RELATIVE` (RELR), 50 `GLOB_DAT`, 5 `JUMP_SLOT`, 7 `ABS64` applied at `d70652b` — 1,156 of 1,195. The other 39 are assigned rather than refused forever: 23 against the symbols it imports from `ld.so`, which M2 binds when the linker is in the directory, 14 `TLS_TPREL64` (M5), 2 `IRELATIVE` (M5b) | — | — |
| `libz.so.1.3.1` | 50 `JUMP_SLOT`, 29 `RELATIVE`, 5 `GLOB_DAT` | — | 50 `JUMP_SLOT` |
| `libsqlite3.so.0.8.6` | 1,331 `JUMP_SLOT`, 1,532 `RELATIVE`, 326 `ABS64`, 55 `GLOB_DAT` | — | 1,331 `JUMP_SLOT` |
| `libssl.so.3` | 770 `JUMP_SLOT`, 2,533 `RELATIVE`, 28 `ABS64`, 16 `GLOB_DAT` | — | 770 `JUMP_SLOT` |
| `libstdc++.so.6.0.33` | 1,076 `JUMP_SLOT`, 1,056 `RELATIVE`, 2,766 `ABS64`, 509 `GLOB_DAT`, 3 `TLSDESC` (M5) | — | 1,076 `JUMP_SLOT` |

`TLS_TPREL64` is M5's, and libc's 14 are the reason M5 has to come before the
resolvers: a resolver is translated code, so it needs the TLS model to exist.
`TLSDESC` is M5's too, for `libstdc++`. `IRELATIVE` is M5b's.

**The libc row is where the arithmetic lives, and it used to be short by 1,094.**
`readelf -rW` lists 101 explicit relocations in `libc.so.6`; the rest of its 1,195
fixups are the 1,094 `RELATIVE` entries packed into `.relr.dyn`, which the loader
decodes and applies (`apply_relr_table`). A table that counted only the explicit
ones would describe the beta's named library at 8.5% of its fixups. The 23 is a count
of relocations: 13 `JUMP_SLOT`, 9 `GLOB_DAT` and 1 `ABS64`, naming 22 distinct
symbols because `_rtld_global` takes two, one of each. They are bound by M2 when the
object that defines them is in the directory the caller names, and refused by name
when it is not; the M1 record listed them as refused while its applied count still
contained them, which was the 1,179 against the 1,156 above; that record now says
1,156 applied and 39 refused.

Every library but libc imports from libc, so loading any of them loads libc first.
That is why libc is the beta's named library: it is the one that has to load for
the others to be possible, and it is the one with the two fixups the sequence now
assigns. Its two `IRELATIVE` entries are the ifunc resolvers for `memchr` and
`strlen`: the addends `0x9bf40` and `0x9f840` are those two symbols in libc's own
symbol table.

**Why `libstdc++` is reachable, and what it would have cost.** `libstdc++` carries
3 `TLSDESC` descriptors and 1,076 `JUMP_SLOT`. The descriptors are M5's, which is
why M5's scope covers both TLS models: without that, `libstdc++` would not load,
and its 4,542 functions — 48.7% of the corpus's 9,325 — would sit outside the
stable's run share while the number still read as a statement about the corpus.
The beta does not need `libstdc++`, because the beta's library is libc; the stable's
number does.

The one object in the corpus with no `DT_NEEDED` at all is
`ld-linux-aarch64.so.1`. It is the dynamic linker, not one of the five libraries
the coverage table counts; its single `GLOB_DAT` names `__stack_chk_guard`, a
symbol it defines itself, and its relative relocations are in the RELR format the
loader already applies (`apply_relr_table`). Whether it loads today is unmeasured,
and entering a function in the dynamic linker is not the demonstration this
release is for.

**The defect count is generated from the label, not written by the person cutting
the release, and this page names the window and the runner.** A checklist in the
release notes is not a gate: it is written on the morning of the release, by the
releaser, and a defect that has been fixed leaves nothing behind to be counted.
So the count comes from the label instead:

- **Label.** `wrong-result`, applied when an issue is filed whose symptom is a
  wrong answer, a wrong address or a silent bad value. The label is promised by
  the scoreboard issue (#87) and does not exist in the repository today; it is
  created before the beta is tagged.
- **Window.** From the `v1.1.0-beta` tag to the `v1.1.0` tag. A `wrong-result`
  issue opened in that window is a beta defect; anything opened before the beta
  or after the stable is outside the count.
- **Runner.** Someone who is not the person cutting the release runs the count at
  the stable tag commit, and records it in the release notes with the command and
  the commit. The person cutting the release does not produce their own gate
  evidence.

**The gate fails closed.** If the label does not exist, or the count was not run
by someone other than the releaser, the stable's gate fails rather than passing
by default. That is the only way a gate resting on a list can mean anything.

**One library is the beta's floor; the share across the corpus is the stable's
gate.** The beta has to show one real library doing one real thing: a named
library from the pinned corpus loaded through the engine, and a named function in
it that calls another returning what `qemu-aarch64` returns. That is the smallest
thing that proves the loader, the binding, the call path and the syscall surface
work together, and it is a floor, not the whole claim. No library in the corpus
can load until M5b lands, which is why M5b is in the sequence before the beta; the
counts are in this section.

**The function and its callee, named.** The gate names `netname2host` in
`libc.so.6`, and `strncpy`, which it calls. Why that one: at `5474966` it is
refused twice over, by its calls and by one bitfield word. It has three `bl`
instructions, and `BL` is the largest blocker cause in `docs/COVERAGE.md` at that
commit, which is M3's subject; and it has one word from the family the decoder
refuses, `0x93407e82`, `sxtw x2, w20`, which is M3b's. After M3 the only refusal
left in it is that `sxtw`, so a gate met with this function is a gate M3 and M3b
both had to move to reach. It returns 0 or 1, so a return-value comparison with
`qemu-aarch64` is possible; the obvious neighbour, `thrd_exit`, calls
`pthread_exit` and never returns, which is why it is not the pick. It reaches no
syscall, no TLS and no vector register, so what it exercises is the loader, the
binding and the call path, which is what the beta exists to prove; and its callees
are pure string functions rather than the hard part. The report emits per-cause
aggregates with one example symbol rather than a per-function record, so what
confirms both ends is the report's row and a scan of this function's own words
agreeing, and this page records that agreement when it happens.

The stable has to show the share of functions that run end to end, measured on
the same corpus the coverage harness uses, which is what M7's criterion says and
what this page does not change. That makes the run-share harness required work
rather than a stretch goal. It is **M6b** in the milestone list above, between M5
and M6: it ships in the beta, which publishes the first number, and the stable's
gate rests on the number it produces then.

**A pass criterion is not lowered to make a release easier.** If the harness
cannot be built in the time available, that is a conversation with the owner
about the release date, not about what the release has to prove.

The workspace version is 1.0.0 today, the same as the newest tag, and moves to
1.1.0 in the release that creates that tag. One number, in
`[workspace.package]`, inherited by both crates, with `scripts/check-version.py`
failing when it and the newest tag disagree.

### The shift, and the number that has to exist to prove it

The eleven releases built a translator that refuses most of a real library: 1,942
of 9,325 functions translate (20.8%), and no library in the pinned corpus loads at all,
because a real object needs relocations, symbol binding, calls, a syscall surface
and TLS before its first instruction runs. v1.1 is meant to be the release where
a real library runs. That is a different kind of claim from a coverage
percentage, and it needs a different number under it.

**That number does not exist yet.** M7 already requires "the share of functions
that run end to end", and nothing measures it: there is no harness that enters a
function through a loaded object, lets it run, and compares the result with
`qemu-aarch64`. Building that harness is M6b in the milestone list: it lands
before M6, so register allocation and the real-library gate are both read through
it, and the stable's gate rests on the number it publishes.

What the harness has to show before its number counts:

1. A function counts only if it is entered from outside the object, returns, and
   its result matches `qemu-aarch64` on the same inputs. A function that lowers
   but is never entered does not count.
2. The number is reported per library and for the corpus, with the digests from
   `scripts/corpus.lock` and the commit it was measured at, the way
   `docs/COVERAGE.md` reports coverage.
3. It cannot exceed the coverage share. A run share above the translate share is
   a bug in the harness, not a result.

**The value of that number is not fixed here, and inventing one would be worse
than leaving it open.** No measurement exists to set it from, and a threshold
picked before the harness exists is a number the project would then work
backwards from. What the gate requires is that the number exists, is measured
across the corpus, and is published with the commit it was measured at; it does
not require the number to clear a bar set in advance. If the owner wants a bar as
well, it is set from the first measured value, not from a guess.

### The floor that shipping already guarantees: 5,008 functions, 53.7%

M3's own criterion is at least 50.0% of the corpus, 4,663 functions, and M3b's
adds at least 345. Both are pass conditions that exist before the work starts, so
a v1.1 that ships cannot land below their sum: 5,008 of 9,325, which is 53.7%.
4,663 is unchanged and 345 is M3b's restated term; the sum was 5,052 while that term
was 389. This is not a target chosen for the release; it is arithmetic over two
criteria that are already fixed, which is why it can be stated before any of the work
is done. M4's syscall surface adds its own measured effect on top and is not counted
here, because it has no coverage floor today.

**What the restatement did to that term, per function.** Of the 389 functions whose
only old cause was bitfield, 333 are still sole bitfield, 56 gained at least one more
cause and sit in no sole column, and 12 arrived from sole direct call when the callee
entered the unit: 389 is 333 plus 56, 345 is 333 plus 12. So 389 - 56 + 12 = 345, and
the difference between the two sums is not functions lost.

**The reachable set is a different claim with its own method.** The floor above is a
promise about two criteria. What the two milestones actually reach is the greedy
accumulation in [`COVERAGE.md`](COVERAGE.md), which already counts the functions whose
whole cause set is covered by the steps taken so far: 5,814 of 9,325, 62.3%, is its
running total after step 3, and 6,390, 68.5%, after step 4. Those two numbers are that
accumulation as the harness prints it, not an independent measurement, and the harness
is what reproduces them. Of the 56 that left the bitfield sole column, 31 still need
only causes these two milestones fix and 25 need a system call or a decoder family;
none of the 56 lowered.

The baseline it is measured from is 1,291 of 9,325 functions (13.8%), and that
figure is an **upper bound rather than a measurement at the tag**: `docs/COVERAGE.md` and its corpus harness
were created after `v1.0.0` was tagged, and the only change to what the translator
accepts between the tag and the measurement commit is the compare family, worth
three functions on `libc.so.6` (234 before, 237 after, both recorded in
`docs/COVERAGE.md`). So v1.0.0 shipped at 1,291 of 9,325 (13.8%) or slightly
below.

Coverage is not the shift, and this section is not a substitute for the one
above: a function that translates is not a function that runs, and a release that
moves the first number without moving the second has not done what it says.
### v1.1 M1: relocations

The loader applies relocations, so a real library's data resolves before any
code runs. The problem statement, the types applied, the types refused and how
each is proved are in [`RELOCATIONS.md`](RELOCATIONS.md).

**Pass criterion:** an `ET_DYN` object whose `.rela.dyn` and `.relr.dyn` use only
the supported types maps through `LoadedLibrary::load`, and after `apply_relr_table`
and the relocation pass every relocated word holds the guest address its type says
it should: `RELATIVE` and `RELR` entries at the object's own load base plus addend,
`GLOB_DAT`, `JUMP_SLOT` and `ABS64` entries at the resolved guest address of the
named symbol. The applied and refused types, with the arithmetic of each, are in
[`RELOCATIONS.md`](RELOCATIONS.md), which the paragraph above already names; every other
type is refused with an error that names the type, the offset and the symbol. A fixture per applied type whose expected words are computed from the
object's own headers, and a real object from the corpus with its applied and refused
counts published against its `sha256` in `scripts/corpus.lock`.

This criterion was restated in engine terms on 26 December 2026. The previous wording
named `loadLibrary`, a member of `NativeBridgeItf`, which made an engine-side gate
signable only by running under ART; the restatement and its reasons are in
[`CRITERIA.md`](CRITERIA.md).

### v1.1 M2: symbol binding and `DT_NEEDED`

The loader resolves the symbols a library imports from the other objects it
needs, so a relocation that names a symbol this object does not define is bound
to the object that does define it. The problem statement, what resolution means
and what each refusal says are in [`SYMBOLS.md`](SYMBOLS.md).

**Pass criterion:** an object that imports a data symbol from a second object
loads, and the fixup points at the second object's copy of that symbol. An
import that no loaded object defines is refused with the symbol name and the
soname it wanted, never bound to zero. The synthetic fixture covers both, and
`libc.so.6`'s 22 imports are classified and reported.

### v1.1 M3: inter-function calls

Code that calls other code. A `BL` whose target lies outside the translated body
must be allowed and must land on the right function, and an indirect call through
a resolved GOT slot (`BR`/`BLR`) must reach the address the relocation wrote,
which is what a PLT stub does on this architecture.

**Pass criterion:** a guest function that calls a second function in the same
object returns the second function's result, and a guest function that calls an
imported function through a PLT stub reaches the bound address. A call to an
address outside the loaded image is refused by name rather than executed. The
one-function contract is replaced by a documented call contract, and the
differential suite covers a fixture where the callee is reached both ways.

### v1.1 M3b: the bitfield family

`SBFM`, `UBFM` and `BFM`, both widths, with the twelve aliases built on them
(`SXTB` through `BFXIL`, and the immediate shifts). The problem statement, the
contract and the steps are in [`BITFIELD.md`](BITFIELD.md).

**Pass criterion:** at least 345 of the corpus's functions newly translate,
function by function, and the report's bitfield row reaches zero sole causes.
345 is the row's sole count after the instrument change of 26 December 2026.
**Restated by decision from 389**, which was the same row's sole count under the
previous instrument: the change re-attributed causes rather than lowering the bar, so
the old number is kept beside the new one and the reason is recorded here rather than
the number being quietly reused. Per function: 333 still sole bitfield, 56 gained
another cause, 12 arrived from sole direct call - 389 is 333 plus 56, 345 is 333 plus
12. A family that is fully implemented must lower all of
them. No function that translated at the branch point may stop translating.

### v1.1 M4: a syscall surface

**The instruction is ISA and the meaning is ABI.** `SVC` decodes and is lowered like any
other instruction: the decoder sees it, the translator emits the host's trap path, and
nothing about the encoding is in question. What the instruction *means* is the operating
system's contract, and that contract differs on the two sides: the number, the registers
that carry the arguments, the register that carries the result, the numbering table
itself, and the structure layouts the calls read and write all differ between Linux
AArch64 and Linux x86-64. No lowering bridges that, because nothing in the guest
instruction says what the host's number for the same operation is. M4 is therefore a
runtime requirement, and the criterion is written to say so.

**Scope, and why it is not "what a library actually calls".** That phrasing was written
while the corpus was imagined as Android libraries. The translator translates between
Linux AArch64 and Linux x86-64, so the criterion names that pair.

**Pass criterion:** a guest that calls each supported number returns what the host call
returns, through the same trap path the translated code uses, and a call the engine does
not support returns a named refusal rather than reaching the host as an accidental call.
The terms a call has to meet - the number mapping, the argument registers, the result
register and the refusal - are section 11 of
[`NATIVE_BRIDGE_CONTRACT.md`](NATIVE_BRIDGE_CONTRACT.md) and are not restated here. The
supported set is the list in that section, and adding a number is an edit to it, so the
set has one home and the terms have one home beside it.

### v1.1 M5: thread-local storage, the models the corpus uses

**Why the scope is both models rather than one.** It was initial-exec only, and the
corpus needs two. libc's 14 `TLS_TPREL64` are the initial-exec model; `libstdc++`
carries 3 `TLSDESC` descriptors, for `std::__once_callable`, `std::__once_call` and
one local descriptor, which is the machinery `std::call_once` uses. A milestone
called thread-local storage that covers one model and leaves the other unassigned
is how 4,542 functions, 48.7% of the corpus, end up silently outside the stable's
run share: `libstdc++` would not load at all, and the number would be a statement
about four fifths of the corpus wearing the name of the whole.

**Pass criterion:** two halves, the same shape as M5b's, because they are the same
kind of claim about a different mechanism. `libstdc++` loads with no refused fixup
of any type the sequence covers, and a function that reads and writes a
thread-local through a `TLSDESC` descriptor returns what `qemu-aarch64` returns for
the same inputs; and a guest that reads and writes a thread-local through the
initial-exec model observes its own value, and the value survives a call boundary.
The models the corpus does not use — local-exec's `TLSLE_*` pair, and
general-dynamic through a `__tls_get_addr` call rather than a descriptor — are
refused by name rather than mislowered.

**A descriptor holds a resolver, not a value, and that is why this milestone and
M5b are closer than their order suggests.** A `TLSDESC` slot is a pair: the address
of a resolver and an argument. Applying the relocation writes both, and guest code
calls the resolver through a `blr` on first use, getting the thread-local offset
back. So M5 needs the same machinery M5b builds — an address written into a slot
that guest code will call, and a way to run what is at that address. The difference
is who supplies it: M5's descriptor can be satisfied by a host stub the engine
recognises, while M5b's resolver is guest code inside the object being loaded and
has to be translated. A reader scheduling the two should know that the second is
the harder half of one idea, not a separate idea.

### v1.1 M5b: ifunc resolvers (`R_AARCH64_IRELATIVE`)

`R_AARCH64_IRELATIVE` names no symbol: its addend is the address, inside the object
being loaded, of a resolver function. Applying it means calling that resolver
during load and writing what it returns into the slot. `libc.so.6` has two, and
they are not anonymous: the addends `0x9bf40` and `0x9f840` are the ifunc symbols
`memchr` and `strlen` in libc's own symbol table.

This is the same machinery M5 needs for `TLSDESC`, with one difference that makes
it the harder half: a descriptor's resolver can be a host stub the engine
recognises, while an ifunc resolver is guest code inside the object being loaded and
has to be translated before it can be called.

**Why it is in the sequence rather than optional.** Every library in the pinned
corpus imports from libc, so loading any of them loads libc first, and libc cannot
finish loading while its two `IRELATIVE` entries are refused
(`crates/proxy-bridge/src/elf.rs`, the `IRELATIVE` arm). Without this milestone the
beta's floor
cannot be met at all. And "apply it by skipping it" is not the soft option it
looks like: the two slots are libc's own GOT entries for `memchr` and `strlen`, an
unapplied slot holds zero, and a translated libc function that calls either through
the GOT would jump to address zero. Refusing the load is the safe behaviour, which
is why the beta's floor is blocked rather than degraded.

**Ordering rule.** Every `RELATIVE`, `ABS64`, `GLOB_DAT` and `JUMP_SLOT` in the
object is applied first; the `IRELATIVE` slots are applied last, so a resolver that
reads a pointer out of the object's data sees the relocated value. A resolver that
faults, or returns an address outside the loaded image and the known host stubs,
fails the load with an error naming the slot, the resolver's address and the
returned address; the object is not left half-relocated and the load is not
retried.

**Pass criterion:** `libc.so.6` loads through the engine with no refused fixup of
any type the sequence covers, and a call made through each of the two ifunc slots —
`memchr` and `strlen` — returns what `qemu-aarch64` returns for the same inputs.
Both halves are required: a load alone would pass with the slots written to
something wrong, and a call alone would pass with the object half-relocated. The
ordering rule is proved by a fixture whose resolver's result depends on a relocated
pointer, and that fixture is part of the criterion rather than an illustration of
it.

**The safety argument, which is not boilerplate.** A resolver is guest code running
during load, before the program starts: the only place in this project where guest
code runs before the engine's invariants are established. So the milestone carries
four things: the resolver runs under the same step budget the translated code
already uses (`STEP_BUDGET_FAULT`); its translation goes into an executable page
the object's text does not own, so W^X holds; a resolver that triggers another load
of the same object is refused rather than recursed into; and the ordering fixture
above is what proves the arrangement rather than describing it.

### v1.1 M6b: the run-share harness

The thing that measures what the stable's gate rests on: enter a function inside
a loaded object, let it run, and compare its result with `qemu-aarch64` on the
same inputs. It sits here, after M5b and before M6, because every mechanism it
needs exists once M1 to M5b have landed — a library has to load before a function
inside it can be entered — and because an instrument is worth most
before the last things it has to measure: placed here, register allocation and the
real-library gate are both read through it, and its own bugs surface while the
engine is small enough to tell whose fault a failure is. It is its own milestone
rather than a clause inside M7 so that a harness which does not exist is a
milestone that has not landed, instead of a gate discovered to be unmeetable on
release day.

**What it will report at this point, said before it is built.** A share well below
the translate share, and possibly close to zero: `libc.so.6` loads by then, but
loading a library is not running its functions, and the corpus is entered one
function at a time. A low number from a new harness cannot be told apart from a
broken harness, which is why the pass criterion carries a control rather than a
share: the
harness has to show a non-zero result on something known to run before its
verdict on the corpus means anything.

**Pass criterion:** the harness reports as running the control library named
below, through its own enter-and-compare path, and it attempts every function in
the pinned corpus that `docs/COVERAGE.md` counts, from the `.deb` files pinned in
`scripts/corpus.lock`. It reports per library and for the corpus: the functions
entered from outside the object, the functions that returned and matched
`qemu-aarch64`, the functions that lowered but were never entered, each with its
reason, and the share that ran end to end, with the corpus digests and the commit
it was measured at. A harness that reports zero on its control library fails,
whatever it says about the corpus. A reported share above the same commit's
translate share in `docs/COVERAGE.md` is a harness bug, not a result, and also
fails the milestone. The share itself is published, not compared with a threshold
fixed in advance.

**The control, as a control library.** Five bodies in a test file are not a control
for this harness. They are `code: &'static [u32]` plus a memory map, which is the
shape `scripts/oracle-harness.py` already enters, so a harness with only a body
path would pass them before any loaded-object work existed. The control has to be
the same shape as the thing measured: an object, loaded, entered by symbol.

- One C source, `crates/translation-core/tests/fixtures/control-lib/control.c`,
exporting five functions with the same shapes the differential fixtures cover:
`control_sum_six`, `control_nested_call`, `control_memory_copy`,
`control_bit_branches`, `control_condition_matrix`.
- Built `-nostdlib -shared` for aarch64: no libc dependency, no TLS, no ifunc. Its
only relocations are relative ones, so it can load before `IRELATIVE` exists. If
the control needed a relocation the engine cannot apply, it would inherit the
blocker it exists to detect.
- Built by `scripts/build-control-lib.sh` with the toolchain the corpus harness
pins. The script asserts the property instead of this page claiming it: it fails if
`readelf -d` shows any `DT_NEEDED`, if any relocation is a TLS model, or if any
relocation type is outside `RELATIVE`, `ABS64`, `GLOB_DAT` and `JUMP_SLOT`. A
reviewer without an aarch64 toolchain cannot check that by reading, so the build
checks it. Neither the source nor the script exists yet: both are named here as
what M6b builds, so until M6b lands this is a specification rather than enforcement,
and the milestone's own pass criterion is what makes it true.
- The `.so` and its SHA-256 are checked in, so the harness needs no compiler at run
time.

**Why a `.so` is committed when the corpus rule says binaries are not.**
`scripts/blocker-report.py` says binaries are never committed, and that rule is
about the corpus: the `.deb` files are downloaded, digest-verified and cached, never
checked in. A test fixture built from a source in this repository is a different
kind of file, and the repository already has one:
`crates/translation-core/tests/fixtures/coverage/coverage_fixture.aarch64.so` sits
beside its `coverage_fixture.c` and its README. The control library follows that
pattern — source, build script, committed object, digest — and the corpus rule keeps
its meaning.
- The harness loads it through the engine, resolves each of the five from
`.dynsym` by name, enters it with fixed arguments, and compares the result with a
host program linked against the same object under `qemu-aarch64`.

A harness that can only run bodies fails this control, which is what a control is
for. The five differential fixture bodies stay where they are, in the differential
suite, and they are not the control any more. The beta's named library and named
function join the control when the beta's own gate lands, and this page records
them then.

### v1.1 M6: register allocation, re-scoped to what the emitted stream is

**What the stream is.** On the pinned corpus the translator's emitted stream at
`ebf8818` is 438,177 instructions for the 1,292 functions that lower, counted from
`real_coverage --dump` by `scripts/exit-copy-census.py`, over the five libraries in
`scripts/corpus.lock`. 70.4% of that stream is one sequence: the exit-path
register-file writeback, 4,672 copies of it at 66 instructions each. Emitting the
sequence once per block instead of once per exit takes the stream to 204,957
instructions, 53.2% fewer, behind a flag that is off by default (#174, head
`f39cca9`, which records the benchmark and both shapes). The shape changed by more
than half and the fixture's speed did not move measurably, which is the most useful
thing this milestone has been told.

**Why the premise does not survive.** M6 was written as "register allocation,
predicted 3x to 3.5x". That figure was an estimate about how much per-block overhead
could be removed, not a rung anyone measured, and the stream puts the overhead
somewhere a register allocator cannot reach: 70.4% of it is the exit copy, and what
allocation can remove is the frame traffic that carries operands inside a block. The
registers available to pin are fewer than the architecture suggests, too: the memory
helpers are reached with `call *%r11` under System V, so a pinned guest register has
to live in rbx, rbp or r12-r15.

**The band it is read against, and the tier it belongs to.** The only measured figure
in this family for what an allocation tier buys is 1.0x to 1.6x, lite to second gear
(`docs/AUTONOMY.md`, "The first moves", item 4; the ranked table in
`docs/SPEED_GAP.md`). It is quoted here as the bound on the optimising tier, not as a
prediction for this milestone. What M6 specifies is first-tier work: a fixed mapping of
a few registers inside a block with the rest spilled, which is what Digitalis's lite
allocator does, not the second tier's SSA, global linear scan and loop hoisting. This
engine sits at the bottom of the band because the host is register-poor: 15 allocatable
general registers against the guest's 31.

**Pass criterion:** a fixed mapping of the six registers this engine can actually pin,
behind a flag, measured on a workload that is not the five-instruction fixture - the
benchmark suite, or the first program that runs through the engine - and published as
a pair: emitted instructions and time, both at one head, with the command. The
fixture is explicitly not the measurement, because the epilogue removal cut the stream
by 53.2% there and moved nothing measurable. If the win on the real workload is inside
the band's noise, that finding replaces the milestone and this page records it.

**Ordering, and what the first gear does to it.** M6 keeps its slot in v1.1 and its
place in the list above: moving a milestone out of the release is a release-boundary
decision, not a documentation one, and the criterion is written so that a null result
needs no such decision. What the evidence does say is where the order of magnitude
is. The rungs put the first gear at 14.9x to 63.5x over an interpreter and the
optimiser rung at 1.0x to 1.6x on top of the first gear, and this project is at 1.84x
over its own interpreter, so the missing order of magnitude is the first gear's and
the allocation win sits on the other side of it. The stream says the same from inside
this engine: the bookkeeping that dominates it is not what costs the time on the
fixture. So M6, run before the first gear, should be expected to land at the bottom of
its band or inside the noise, and the criterion above says what that means. If the
order is ever revisited, the optimiser rung belongs after the first gear, and which
piece of the first gear carries it here - dispatch, chaining, or the guest-to-host
map - is not measured yet; finding that is what the first-gear milestone is for.

### v1.1 M7: a real aarch64 library runs unmodified, and everything is re-measured

This milestone does not introduce a new demonstration. The beta already gated one:
a named library loads through the engine and a named function in it that calls
another returns what `qemu-aarch64` returns. M7 re-proves that demonstration on
the release, after the beta's defects are closed, and adds the measurement the
beta's harness exists to produce.

**Pass criterion:** the beta's demonstration passes again on the stable's code,
with the function still **calling at least one other function**, so the gate cannot
be met with a leaf that calls nothing: the call path is the thing M2 and M3 exist
to make work, and a leaf would prove neither.

The share of functions that run end to end is the part M7 adds, measured by the
harness the beta shipped, on the same corpus the coverage harness uses, with the
same definition of "runs end to end" that `docs/COVERAGE.md` uses today. That
number is what says whether v1.1 moved the engine or only the demonstration.

The coverage harness, the benchmark table and the contract are re-measured and
published together, each labelled with its host.

### After the ten: how v1.1 keeps growing

The ten above are the floor. What comes after them is ordered but not yet written.
It may be written ahead - several milestones at once, the way this page was - and
what matters is not when it is written but when it stops moving: **a criterion is
frozen when its branch opens, and a later change is a recorded decision with its
reason and its date.** That is checkable against the pull request history, and it
is the rule this page has followed: every amendment so far landed before the work
it governs started.

The order is the owner's, agreed with the agent coordinating this work, and it is
this:

1. **A real program runs, not just a library.** The shift the ten make is a
   library whose functions run. The next one is a program: an aarch64 executable
   that starts, does its work and exits through the engine, which adds process
   startup, `argv` and the environment, and the exit path to what the ten build.
2. **Speed.** The translator against native code, on the same host and the same
   workload, recorded the way `docs/BENCHMARKS.md` records it now. No target is
   fixed here, because a target picked before the measurement is a number the
   work would then be aimed at backwards.
3. **The bridge interface, on the engine's own terms.** `proxy-bridge` implements
   `NativeBridgeItf`, and what this project owes is the interface: its callbacks behave
   as [`NATIVE_BRIDGE_CONTRACT.md`](NATIVE_BRIDGE_CONTRACT.md) says they do, including
   the namespace callbacks the load path reaches before it reaches a translated
   function. This row claims no consumer; a vendor ROM, a vendor UI and running a
   vendor OS on a PC are out of this project ([issue #87](https://github.com/omarabdhkem/Barzek/issues/87#issuecomment-8084656010)), and the
   interface is the surface that stays.
4. **Whatever else earns its place.** The test is the one M3b passed: a measured
   number ranked against the alternatives, in `docs/COVERAGE.md` or a successor,
   rather than a preference.

**What "large" means.** A release that grows without a stated level is a release
that ships whenever someone is tired, so v1.1 carries one. It has two kinds of
clause, and they are not the same thing: **levels**, which are numbers that can
rise, and **capability gates**, which are yes or no and add no number. Saying that
every added milestone raises a level would be false for most of what comes next,
so the two are kept apart. Before the stable ships: every milestone in the release
has its own pass criterion met, each frozen before its work started; every level is
at or above its mark; and every capability gate passes.

**The levels.**

- *Coverage*: the share of the corpus that translates is at or above the highest
  this page has ever recorded, with the date at each rise. Today that is 5,008 of
  9,325 functions, 53.7%, the sum of the two restated floors above. It is a high-water mark rather than a sum over whatever
  happens to be in the release, because a sum over the release can be lowered by
  dropping a milestone and still read as true.
- *Run share*: measured by the harness the beta ships, published for the corpus
  with the commit it was measured at, and above zero for at least one library from
  the pinned corpus.

**A floor counts only if it is a set no other floor counts, and the sets are
named.** M3's 4,663 and M3b's 345 can be added because they are disjoint: a
function whose only blocker is the bitfield family does not translate until M3b
lands, so it cannot be inside the 4,663 that M3's criterion counts. Disjoint as sets
does not mean nothing moves between them: 12 functions did, in one direction, when
the instrument change put the callee in the unit. The first
future milestone with a share floor has to name its set the same way, or its floor
is counted twice.

**A mark found to be wrong is corrected by a recorded decision** naming the old
number, the new one and the reason. Without that rule a mark is either an
unreachable bar or a bar that gets quietly lowered, which is the thing it exists to
prevent. This project has already published a wrong number in this area:
`RELOCATIONS.md` was published as 1,179 fixups applying where the corrected count
is 1,156, and the correction was made as a recorded decision in #98 with the
arithmetic, rather than an edit in place.

**The capability gates**, which add no number and are not claimed to raise one:

- *A program runs.* A named aarch64 executable starts, does its work and exits
  through the engine with the same exit status and the same output as under
  `qemu-aarch64`; the share of its own functions that ran is published; and that
  share is at least what the harness reports for the same code loaded as a library.
  One executable running one function would be weaker than the beta's own library
  gate, so it does not count.
- *Speed.* The translator's ratio against the native reference, on one pinned host,
  is not worse than the last ratio recorded on that host. `docs/BENCHMARKS.md`
  records 13.29x for `v1.0.0` on a GitHub Actions `ubuntu-latest` runner (workflow
  run `51747519524`, commit `876bafd`), so there is no first-number problem; and the
  same table says the ratio does not travel between hosts, because the native
  reference alone moved 1.50x between two of them. The ratchet is void if the host
  changes, rather than comparing across it.
- *The bridge interface, on the engine's own terms.* **The interface's callbacks behave
  as the contract says.** `NativeBridgeItf`'s callbacks - the load path, the trampoline,
  and the namespace callbacks the load path reaches before it reaches a translated
  function - return what [`NATIVE_BRIDGE_CONTRACT.md`](NATIVE_BRIDGE_CONTRACT.md) says
  they return, and refuse by name where it says they refuse. **This row claims no
  consumer:** a vendor ROM, a vendor UI and running a vendor OS on a PC are out of this
  project ([issue #87](https://github.com/omarabdhkem/Barzek/issues/87#issuecomment-8084656010)), so the row is the interface, not a path to one.

  **What a consumer would need is recorded rather than gated.** An arm64 library built
  with the NDK, loaded by bionic under the `qemu-user` the differential job already pins,
  on an API 24 and an API 28 system image, with no device - returning through
  `proxy-bridge` the same result as the same library under `qemu-user` alone, reached by
  the namespace path the runtime uses rather than around it - with the images, their
  revisions, the NDK version and the command as part of the record. None of that is in
  the repository today, and this row does not wait on it: whoever takes a consumer
  re-derives it from here.

  **What satisfies this row today does not count.** The end-to-end test in
  `crates/proxy-bridge/tests/e2e_native_bridge.rs` writes a synthetic 0x700-byte ELF
  that this project compiled itself, calls the `NativeBridgeItf` vtable from a host
  harness and executes `add`. It exercises the code path, not the interface's documented
  behaviour under a loader, so a reader would take it as this milestone being met.

  **The namespace work is part of the milestone, not an assumption behind it.** This
  bridge advertises version 3 and its namespace callbacks are documented stubs -
  `isPathSupported` returns false, `createNamespace` returns NULL, `linkNamespaces`
  and `initAnonymousNamespace` return false, each with an error
  (`docs/NATIVE_BRIDGE_CONTRACT.md`) - while AOSP's `libnativebridge` calls
  `NativeBridgeLoadLibraryExt` only when the bridge is compatible with
  `NAMESPACE_VERSION` (3) and `getVendorNamespace` only when it is compatible with 4,
  and this bridge's `isCompatibleWith` is false for everything above 3.

  **What the source establishes.** In
  `art/libnativebridge/include/nativebridge/native_bridge.h`, `loadLibraryExt` documents
  its `ns` parameter as the namespace to load in, and both getters say "or null if it was
  not set up for the device" - the header alone says nothing about a null meaning the
  unisolated path. The behaviour is in `art/libnativeloader/native_loader_namespace.cpp`:
  `GetExportedNamespace` returns an error, "namespace does not exist or exported", when
  the bridge getter gives null, so that load fails; `GetSystemNamespace` instead builds a
  namespace from `nullptr` when neither "system" nor "default" is exported, with the
  comment that `nullptr` also means the default namespace to the linker; `Load` then
  calls the extended load with no null check, and this bridge forwards that pointer to
  plain `loadLibrary`, so the library translates unisolated. `Create` returns an error
  when `NativeBridgeCreateNamespace` gives null.

  **Both outcomes are real, and which one you get depends on which namespace the load is
  in.** The system and default path loads unisolated; an app's own classloader namespace
  fails at namespace creation, because this bridge's `createNamespace` returns null. Both
  are behaviour of the interface this row has to name, and the row claims only what it
  proves: the path is read from AOSP's loader source, not observed in a running ART.

  **What this row still would not prove:** ART calling the bridge for an app process.
  No ART, no zygote, no JNI, no app lifecycle - so an app that boots is not what
  passing this says.

**The levels rise and the gates get passed; neither is fixed here.** The run share
does not exist until M6b lands and its first number will be low, and a milestone
added after this page may raise the coverage mark. When either happens the page
records the new mark and the date. A release meant to be large needs a bar that
grows with it; a bar fixed today would be one that shrinks as the work does.

## Milestones

### M1: Separate the two execution strategies

Rename the executor to `interpreter.rs` and export `ReferenceInterpreter`
with the same public surface. Add `InterpreterBackend` and
`TranslatorBackend` implementations of `TranslationBackend`. `getTrampoline`
selects `TranslatorBackend`; a function the translator cannot lower returns
`UnsupportedInstruction`, with no fallback to the interpreter. (Later than this
milestone the trampoline path selects `TranslatorInterpreterBackend`, and since
v0.9 every instruction the decoder produced was lowered, so the fallback was
reachable only for a word the decoder refused. That held until the v1.1 M3
decode, when `BR` and `BLR` began to decode and the translator refuses them by
name.)

**Done when:** the existing end-to-end tests pass through an explicit backend
choice, and a test asserts that an unsupported function returns an error
rather than running interpreted.

**Status:** done in `v0.5.0-alpha` (PR #21, merge commit `f47ca10`).

### M2: Differential harness

New test target `crates/translation-core/tests/differential.rs`, reusing the
A64 fixture bodies from the proxy-bridge algorithm tests. For each fixture,
run both backends with the same arguments and compare the returned `u64`,
the final guest register file (X0–X30, SP, NZCV), and the final guest memory
image. Add a CI job that runs the differential suite on every pull request.

**Done when:** the suite is green with `TranslatorBackend` returning
`UnsupportedInstruction` for everything, and fails loudly if a backend is
missing.

**Status:** done in `v0.5.0-alpha` (PR #23).

### M3: Translator v1: straight-line code, no flags

Lower A64 to a small internal IR. Register allocation v1: all 31 guest
registers live in a fixed spill area in the trampoline stack frame, no
liveness analysis. Emit x86_64 for `ADD`, `SUB`, `AND`, `ORR`, `EOR`, `MOV`
(register), `MOVZ`, `MOVK`, `LSL`, `LSR`, `ASR`, `LDR`/`STR` (immediate and
register offset), and `RET`, into the existing W^X page.

**Done when:** the straight-line fixtures (array sum, bit mixing, memory
access) pass the differential suite through `TranslatorBackend`.

**Status:** done in `v0.5.0-alpha` (PR #29). Note that the register-offset
`LDR`/`STR` forms named here did not actually land until `v0.8.0` (PR #55);
that is the gap between the plan and the tag, and it is why v0.8 exists.

### M4: Flags and control flow

Map NZCV onto host flags where the semantics match and materialize it into a
dedicated byte in the frame otherwise. Lower `B`, `BL`, `B.cond`, `CBZ`,
`CBNZ`, `TBZ`, `TBNZ`, `RET`. Basic-block discovery stays bounded to the
function body. Indirect branches (`BR`, `BLR`) remain unsupported and return
an error.

**Done when:** the Fibonacci and nested-call fixtures pass the differential
suite through the translator.

**Status:** done in `v0.5.0-alpha` (PR #37, merge commit `60a044e`). The block
model, the two-pass lowering and the `BL` dispatch policy are written down in
`docs/TRANSLATION_MODEL.md`.

### M5: Wire the persistent cache into the trampoline path

`getTrampoline` looks up the SHA-256 code cache before translating. Cache key:
ELF digest + backend identity + a version constant for the supported
instruction subset, bumped whenever lowering changes. Keep the payload
checksum validation on lookup.

**Done when:** a test translates a fixture twice across two processes and
asserts a cache hit the second time, with identical results.

**Status:** done in `v0.5.0-alpha` (PR #38, merge commit `fbb756f`).

### M6: Measure honestly, then write it down

Criterion benchmark comparing interpreter, translator, and a native C
reference on the same fixtures. Put the three numbers and the slowdown ratio
in the README, next to the project status.

**Done when:** the README contains a real measured table, and the repository
description matches it.

**Status:** done in `v0.5.0-alpha` (PR #40, merge commit `1757df0`). The table
in the README is real and says so, but it was measured on the v0.5.0-alpha
engine and has not been re-measured since v0.6, v0.7 or v0.8 changed lowering.
Re-measuring on the shipped engine is part of the v1.0.0 gate, because a number
from four releases ago is a claim about code that no longer exists.

### M4b: Randomized differential oracle (RISU)

Add a randomized instruction-sequence oracle before any performance work.
Generate ARM64 sequences, run them through the interpreter and through an
independent oracle (qemu-aarch64, the same one `scripts/oracle-harness.py`
already uses), then run the same sequences through the translator.

**Why it sits here:** hand-written fixtures catch wrong-instruction bugs by
luck. Both decoder bugs found on the night of v0.8 (an `EXTR` emitted in the
wrong instruction form, which desynchronised the block and segfaulted, and a
`LDRSW` decoded as a store because the load bit was taken as `opc & 1`) were
found only because a fixture happened to name that case. Random sequences find
that class systematically, and they need nothing the engine does not already
have: the decoder, the interpreter, and an oracle.

**Provenance:** proposed by an outside technical review in Discussions (#53).
The same review proposed going straight to running a real aarch64 C library
(zlib, lz4) and then CoreMark; that ordering was not adopted, because a real
library cannot run before relocations, syscalls and TLS exist, and those stay
out of scope in the Non-goal section above. The randomized oracle does not
depend on them, so it is adopted here and the rest is deferred to whenever that
non-goal is revisited.

**Done when:** a generator produces a bounded number of sequences per run, every
sequence the translator claims to support agrees with the interpreter and with
the oracle on the return value, the full register file, `SP`, `NZCV` and the
final guest memory image, and the run is part of the differential CI job.

**Status:** shipped in `v0.10.0`, both parts, with the second part's limits stated
below.

Part one: a run generates 256 sequences, sends every one through the interpreter
and through the translator, and asserts the two agree on the return value, all
31 registers, `SP`, `NZCV` and the final memory image.

Part two: the same corpus is adjudicated against qemu-aarch64. `ORACLE_RANDOM_DUMP`
writes it out, `scripts/oracle-harness.py` builds one static aarch64 program per
case, runs it under the emulator and compares the same state. The harness maps
the guest stack itself at a fixed address, links each body where the case says
it ran rather than at one shared address, and prints the emulator version, the
host, and the number of retries.

Both are steps in the differential CI job. A green run reports the case count,
zero findings and zero retries.

The retry exists because the emulator was seen to die silently, before writing
anything, on one to three cases per run and a different case each time, on hosts
where the same case passes repeatedly. A semantic difference cannot look like
that: it produces a state block that differs. So a silent death is retried once,
and a second one is still a harness error naming the case and the addresses it
was given. Every retry is counted and printed even when the count is zero,
because a rising rate is a reason to trust the adjudication less, not a detail
to absorb.

The two parts are different strengths of claim. Agreement with the translator
catches lowering bugs, because the interpreter and the translator are separate
code paths over the same decoder. Agreement with an independent emulator also
catches decoder and interpreter bugs.

## What v0.9 is

v0.9 is **variable shifts, plus the roadmap truth pass this page is.** No
other feature work.

The decoder already produces `LslVariable` and `LsrVariable`; they are the only
two variants outside `is_supported`, and `hash-mix` is the only fixture the
differential suite still rejects by name. When they lower, the suite has no
explicit rejection left, and the test that lists rejected fixtures stops
naming one and starts asserting the list is empty. That is a state someone can
verify with `cargo test --test differential`, which is worth its own tag.

M4b is **not** in v0.9. It is `v0.10.0`. It is a new subsystem (generator,
oracle wiring, CI) and bundling it would hold back the "no rejections left"
state for however long it takes. `v1.0.0` follows M4b with the measurements
re-taken.

## Definition of done for v0.5

A synthetic ARM64 ELF containing a function with a loop, a conditional, a
memory access, and a nested call is loaded through `NativeBridgeItf`,
translated to x86_64, executed from the trampoline, and produces a result
identical to the interpreter, with the translated path measurably faster than
the interpreted one.

**Met** in `v0.5.0-alpha` (PR #41, merge commit `0feb7ac`).
