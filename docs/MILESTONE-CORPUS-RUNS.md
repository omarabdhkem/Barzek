# The corpus runs: libc loads, `jrand48_r` runs, and the answer matches `qemu-aarch64`

**What this cannot do, stated first.** Nothing on this page has been entered. The engine has never executed one of the addresses it is about, and the milestone's job is to enter one. What it rests on is a measurement: **4,180 bodies the translator already accepts, at addresses no symbol in the library names**, in `libc.so.6` among the five pinned libraries. Of those, **1,022 also translate as a unit with their own callees present**. How many run is not known, and that is what step 1 exists to find out. One function entered with an argument a test built is a proof of the path, not of the library. A reader who wants "Barzek runs libc" is not served by this page and should not be told they are.

## The specimen, and why it is this one

The specimen is `jrand48_r`, found by measurement rather than picked. Every exported `FUNC` symbol in the pinned libc was asked four things: does its body decode to a terminator, does the translator accept it alone, does a unit of it plus its callees translate, and does it call at least one other function, so that the dispatch this milestone is about is actually exercised.

**2,251 exported functions, 2,105 decode, 1,898 of those lower, 31 survive the callee requirement.** That funnel is the most informative number here. The constraint on running real libc code is not the decoder (94% decode) and not the translator (84% of those lower); it is that a function's callees have to translate too. A reader who sees only "31 candidates" will think the decoder is weak, and the funnel says where the work actually is.

`jrand48_r` was picked from the 31 for what the test needs: deterministic, no clock, no syscall, no allocation, and it both returns a value and writes through a pointer, so the differential compares two things rather than one. The test uses at least two inputs, one of them the case that exercises the state it writes - one input proves the path, two prove the function.

**And the specimen this replaced.** The first draft of this page named `netname2host` calling `strncpy`. Both of those lower on their own; **neither translates once its callees are supplied, because the callees do not decode at all.** `strchr` (`0x9d8c0`) refuses at `+0xc`, `strnlen` (`0x9fd00`) at `+0xc`, and `strncpy`'s own `0xa3300` and `0xa3d00` at `+0x28` and `+0x2c`, all on words in the Advanced SIMD encoding space. That is the next milestone's business, and it is named below rather than discovered later.

## What the repair changed, and what this milestone leans on

Seven steps moved the engine's foundations, and every one of them is load-bearing here. The milestone is not a new plan laid over the old one; it is what the repaired tree makes possible for the first time.

| the repair step | what it left behind | what this milestone uses it for |
| --- | --- | --- |
| the loader moved into the engine, `barzek-run` is the way in | `translation-core::guest` owns the loader; `barzek-run <library> <function> [args]` loads, maps and enters a function and prints the result | the command at the end, and the load that starts everything |
| the guest enters on its own stack pointer | the entry stub reads the pointer from the memory region, on both backends | `netname2host` has a frame; a zero `sp` faults on its first store |
| each library gets a reserved guest range | a window per library, and `--pair` with two libraries resident | libc's own address is real, so a pointer it computes is a pointer |
| the translated code reads the library's address at run time | `GuestContext.pc`, and every emitted address is base plus offset | a cached translation of libc is true at the address libc lands at |
| an error is separate from a result | the engine returns an error rather than a number that might be a fault | a refused call and a returned zero are told apart |
| the CodeMap is on the path the runtime takes | the runtime dispatches to a body it translates on demand | the mechanism this milestone extends to a target the unit does not hold |
| `adler32` from zlib, against zlib's own answers and then qemu | the first real library code executed by the engine, and a comparison that is not with itself | the shape of the test this milestone repeats on libc |

The last one is the precedent that matters. Step 7 proved the engine can run a real function and be checked against an outside implementation; what it did not prove is that the *loader* can deliver that function, because the adler32 test cuts bytes out of the object and maps them. This milestone closes that gap: the function arrives through `LoadedLibrary::load`, relocations applied, in a guest range.

## Where the tree is today, measured

Two facts, each with the command that produced it, both at `f4ad9a0`.

**libc does not load, and the reason is two fixups.** The tree asserts it: `crates/translation-core/src/guest/elf.rs`, test `libc_does_not_load_yet_and_says_why`, requires `LibrarySet::load` on the pinned object to fail as an unsupported image, with zero `TLS_TPREL64` refusals and exactly two `IRELATIVE` ones, and the message "the loader refuses 2 fixups in this set". TLS applies now; the two ifunc slots are what stands between the loader and libc.

**`netname2host` and `strncpy` do not translate, and one cause holds both.**

```
python3 scripts/blocker-report.py \
  --image <the pinned libc6 extraction>/usr/lib/aarch64-linux-gnu/libc.so.6 \
  --names names.txt --label libc.so.6          # names.txt: netname2host, strncpy
```

prints `functions: 0 of 2 lower end to end`, and then `distinct words: 47 of 47 lower`. Every word in both functions is in the supported subset - the bitfield word the roadmap recorded as this function's decoder blocker is gone - and the only thing refusing them is a target the unit does not hold:

```
fix direct branch (B/B.cond/CBZ/TBZ) outside the unit: +0 functions, 2 affected, e.g. strncpy+0x64
fix direct call (BL) to a target with no body in the unit: +0 functions, 2 affected, e.g. netname2host+0x20
no cause unlocks a function on its own: every blocked function needs at least two fixes
greedy order: 1. both of the above: +2 functions (running 2 of 2)
```

So this milestone's first mechanism is not decoder work. The dispatch exists - the repair built it and a body at an address no symbol names can already be held - and what is missing is discovery: an address nobody named has to be proposed, and then decided on its bytes. That is what `.eh_frame` supplies and what step 1 tests.

**What those targets were, read from the object's own words** - kept because it is how the first specimen was chosen, and because it is where the SIMD milestone came from. `netname2host` calls `strchr` at +0x20 and +0x34 and `strncpy` at +0x6c, and it saves `x29`/`x30` with `stp x29, x30, [sp, #-48]!` at +0x04 - which is why the guest's stack pointer is on this milestone's path at all. `strncpy` calls `strnlen` at +0x28, calls `0xa3d00` at +0x44 and tail-branches to `0xa3300` at +0x64. `strnlen` and `strchr` are exported symbols; **`0xa3300` and `0xa3d00` are not named by any symbol in the object** - they are entry points inside glibc's string implementation, which is exactly the case a symbol-built code map cannot place a body at.

The two symbols, for a reader who wants to look at them: `netname2host@GLIBC_2.17`, 140 bytes at vaddr `0x133e00`; `strncpy@@GLIBC_2.17`, 104 bytes at vaddr `0x9fbe0`. Both in the object pinned by `scripts/corpus.lock`, digest `0966fc3d…4f5` for the `.deb`.

## How many bodies the map is missing, and why the first count was wrong

This is the measurement the milestone rests on, and it carries its own correction.

**The withdrawal.** The first count of unnamed entry points said 13,553 call and branch targets were missing across the corpus. **92% of that was data read as code.** The instrument walked each symbol's byte range with a mask over raw words and treated every word matching the `BL`/`B` encoding as a branch, which reads the jump tables and literal pools embedded in `.text` as code. Walking the same bytes with the engine's own decoder, and stopping at the first word that is not an instruction, the same measurement gives **1,461 targets, 1,457 of them in libc**. A number produced by a mask is not a measurement, and the correction is on this page so that the next reader does not trust one.

**The finding that replaced it.** A stripped shared object still ships `.eh_frame`, and its FDEs give a start address for every function the unwinder can cross. In all five pinned libraries `.eh_frame` is present, every FDE start lies inside `.text`, and the FDE ranges tile `.text` from its first byte to its last. Against the 8,264 addresses the symbol tables name, the FDEs name **5,369 more** that no symbol does. None of the 5,369 falls inside another symbol's declared range, so none is a cold fragment of a named function.

**Of those 5,369, asked in order** - does it decode as a well-formed body, does the translator accept it on its own, does a unit of it plus its in-range callees translate:

| library | FDE starts no symbol names | decode | **lower** | translate as a unit |
| --- | --- | --- | --- | --- |
| `libc.so.6` | 1,246 | 1,099 | **918** | 245 |
| `libz.so.1` | 38 | 35 | **29** | 12 |
| `libsqlite3.so.0` | 1,391 | 1,290 | **1,099** | 169 |
| `libssl.so.3` | 1,937 | 1,860 | **1,645** | 531 |
| `libstdc++.so.6` | 757 | 698 | **489** | 151 |
| **total** | **5,369** | **4,982 (92.8%)** | **4,180 (77.9%)** | **1,108 (20.6%)** |

Measured at `8949c8d` with `crates/proxy-bridge/examples/fde_entry_coverage` over the five objects pinned by `scripts/corpus.lock` (libc6 `0966fc3d…4f5`, zlib1g `0e41b3d7…dff`, libsqlite3-0 `5b09efca…3aa`, libssl3t64 `18edc2b1…5ca`, libstdc++6 `6669b0c5…bee`).

**The difference is not a defect, and it is three things.** Of the 1,187 FDE starts that do not lower, **252 refuse a word** the decoder does not implement, **135** decode but never reach a terminator inside the FDE's own range, and **687** decode cleanly and the translator still refuses them. **An FDE is a candidate list, not an answer.** A rule that added every FDE start to the map would hold 252 bodies that cannot be decoded and 687 that cannot be translated, and it would be trusting a table over the bytes.

**What decides whether a body can run.** A body that lowers alone is a body in the map. A body that runs needs the callees it reaches to be present too. Of the 4,180: **1,022 translate with their own FDE callees present**, 3,158 have at least one callee that does not translate yet, and **86 could not translate alone and do translate once their callees are supplied** - which is the mechanism this milestone is about, already visible in the measurement.

**The check that the entry test is not loose.** Sampling 200 FDE starts that no symbol names and testing the first word for a real entry marker (`paciasp`, `bti`, `stp fp,lr`, `sub sp`) gives 785 of 838. The same test on named symbol starts gives 888 of 888, so the 93.7% is not the test being generous. `libstdc++`'s 180 of 200 is the library to look at first, and 489 of its 757 still lower.

## The gate: six steps, and the test that decides each

Every row names a sentence a reader can check. A step that a reviewer would recognise when they saw it is not a step: this project has already paid for that mistake once.

| # | what has to be true | decided by |
| --- | --- | --- |
| 1 | a body at an address no symbol names is discovered and entered: the `.eh_frame` proposes the address, and the bytes and the translator decide whether it is an entry | a fixture whose entry calls an address the map does not name as a symbol, and one that branches to such a body; both return the callee's value on the interpreter and on the translator, the two agree, and the census prints the same count at the head being claimed |
| 2 | `jrand48_r` translates, and its callees with it | the blocker report over the name prints `1 of 1 lower end to end` with an empty blocker set, at the head that is being claimed |
| 3 | `libc.so.6` loads with no refused fixup of any covered type | `libc_does_not_load_yet_and_says_why` flips: `LibrarySet::load` succeeds on the pinned object, and the test names its sha256 rather than a refusal count |
| 4 | a call through each of libc's two ifunc slots returns what `qemu-aarch64` returns | a fixture that calls `memchr` and `strlen` through the slots the loader resolved, compared with the same call under `qemu-aarch64` |
| 5 | `jrand48_r` returns what `qemu-aarch64` returns for the same input, and fills the same bytes | a differential test over at least two inputs, one of them exercising the state it writes: the same arguments and buffer through the engine and under `qemu-aarch64`, the return value and the buffer both compared |
| 6 | a reader can run it in one command, and the number is measured at the head rather than typed | `barzek-run libc.so.6 jrand48_r <seed>` prints the value `qemu-aarch64` prints; and the census runs in CI on every push, its step summary carrying the total, the share and the commit it checked out |

**Why step 1 comes before step 3.** They are independent mechanisms, and either order works for the work. The order is for the reader: step 1 is the one that can be tested with a fixture the tree owns, so it can land and be wrong cheaply, while step 3's test can only be written against a 2 MB object nobody can debug a refusal in. Step 1 is also where the milestone's own premise gets tested: whether an address nobody named is a body the engine can hold and enter, which is the question the 4,180 bodies below answer for lowering and nothing answers yet for running.

**Why step 4 is not folded into step 3.** Loading libc and *calling through* what it built are different claims: the loader can resolve both ifunc slots and the engine still be unable to enter the address one returns. The two slots are named separately because they are the only two in the object, and a milestone that claimed "ifuncs work" off one would be claiming a family from a sample of one.

**What step 6's second half is not.** It is not a new job design. The job that certifies the rows at the tagged head was specified in #217 and has never been built; this step is where it gets built, because a share printed in a step summary beside the commit is the only form of that number that cannot go stale in a page.

## The next milestone, named now: Advanced SIMD

glibc's vectorised string routines refuse inside their first 0x30 bytes on words in the Advanced SIMD encoding space. The acceptance set is four addresses that must go from refusing to running: `strchr` at `0x9d8c0`, `strnlen` at `0x9fd00`, and `strncpy`'s two unnamed callees `0xa3300` and `0xa3d00`. Named here so that it is a milestone with a test rather than a guess about what the decoder lacks.

## What is deliberately not in it

- **The IR.** It stays deferred, and this page does not gesture at it. The repair's own framing put it behind the four boxes on the right of the design note - standalone code, memory ready, one path, clear error - and those four are now in the tree; the IR is the next decision, not the next step. Nothing here depends on it and nothing here presumes it.
- **The other three libraries.** `libz`, `libsqlite3`, `libssl` and `libstdc++` stay where they are. `libstdc++` needs `TLSDESC`, which libc does not, and a milestone that took both would be a programme.
- **The run-share harness.** What share of the corpus actually runs, rather than lowers, is a different measurement with its own harness, and one function is not a share.
- **The syscall surface and the register allocator.** Neither is on the path this milestone walks: `netname2host` reaches no syscall, and nothing here is measured for speed.
- **Any release.** No tag, no beta, no date, and no gate written as if a tag existed. When the release happens is the owner's decision and this page does not make it.

## What would stop this rather than let it land unmeasured

- If a target outside the unit cannot be dispatched without changing the engine's interface - the way `Outcome.next` and the context already carry the next address - that comes back as a question before any code, in one line.
- **The non-symbol targets are where this milestone is most likely to die, and that is written here rather than discovered later.** `0xa3300` and `0xa3d00` have no symbol, so a dispatch that needs a body in the code map cannot resolve them as written. If the map cannot hold a body at an address no symbol names, the honest form of step 1 is a refusal that names the address and says `strncpy` is still blocked - a red that tells the truth beats a green that entered an address nobody named.

  **Which way the pressure runs, before anyone feels it:** a named refusal with `strncpy` still blocked is the result the director would rather have than a widened symbol table. Growing the symbol table's authority until the address resolves would make the gate pass and the engine less honest, and it is the failure this project has paid for twice - a number that looked better than the tree it described.
- If libc's load turns out to need a relocation outside the types the loader covers, the load stops and the type is named; it is not applied quietly to make a gate pass.
- If `qemu-aarch64` cannot run in the job, the comparison is a local run whose output is recorded beside the fixture and the job says in its own summary that it did not compare - the failure mode to avoid is a job that goes green because the comparison was skipped.

## What this takes over, and what it leaves alone

- **#218** (the M5/M5b milestone) carries this milestone's steps 3 to 5 in the tree as it stood before the repair, when the loader lived in the bridge. Its gate is this gate. Whether it closes into this page is the director's decision; leaving two pages claiming one gate is the state this project has already been burned by.
- **#217** (the CI job that certifies rows at the tagged head) is step 6's second half. It is not duplicated here: the step names the job, and the issue owns its design.
- **#209** is untouched. It closes when the paper quotes a coverage figure with the head it was measured at, which is not this milestone's work.

## Constraints

- Every number carries the commit it was measured at and the command that produced it, in the same sentence.
- Nothing here may depend on a codespace being started.
- A row is signed only at a head whose tests are green, and the verdict comes before the merge.
- The corpus list is closed before any measurement; nothing here adds a library to it.
