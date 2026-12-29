# The corpus runs: libc loads, `netname2host` calls `strncpy`, and the answer matches `qemu-aarch64`

**What this cannot do, stated first.** It cannot make the corpus run. At this head four of every five functions in the pinned five-library corpus do not lower, and nothing in this milestone moves that ratio; the number is the scoreboard's, and this page does not restate it. What it buys is smaller and harder: the first execution of code this project did not write, loaded by the engine's own loader, calling a second function, with the answer compared against a second execution environment. One function entered with an argument a test built is a proof of the path, not of the library. A reader who wants "Barzek runs libc" is not served by this page and should not be told they are.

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

So this milestone's first mechanism is not decoder work. It is the one thing the repair built the dispatcher for and then left refused at translation time: a call or a branch whose target the unit does not hold.

**What those targets are, read from the object's own words.** `netname2host` calls `strchr` at +0x20 and +0x34 and `strncpy` at +0x6c, and it saves `x29`/`x30` with `stp x29, x30, [sp, #-48]!` at +0x04 - which is why the guest's stack pointer is on this milestone's path at all. `strncpy` calls `strnlen` at +0x28, calls `0xa3d00` at +0x44 and tail-branches to `0xa3300` at +0x64. `strnlen` and `strchr` are exported symbols; **`0xa3300` and `0xa3d00` are not named by any symbol in the object** - they are entry points inside glibc's string implementation, which is exactly the case a symbol-built code map cannot place a body at.

The two symbols, for a reader who wants to look at them: `netname2host@GLIBC_2.17`, 140 bytes at vaddr `0x133e00`; `strncpy@@GLIBC_2.17`, 104 bytes at vaddr `0x9fbe0`. Both in the object pinned by `scripts/corpus.lock`, digest `0966fc3d…4f5` for the `.deb`.

## The gate: six steps, and the test that decides each

Every row names a sentence a reader can check. A step that a reviewer would recognise when they saw it is not a step: this project has already paid for that mistake once.

| # | what has to be true | decided by |
| --- | --- | --- |
| 1 | a call or a branch whose target the unit does not hold is resolved at run time instead of refusing the unit | a fixture where the entry calls a function the unit does not contain, and one where it branches to a body it does not contain; both return the callee's value, on the interpreter and on the translator, and the two agree |
| 2 | `netname2host` and `strncpy` translate | the blocker report over the two names prints `2 of 2 lower end to end` with an empty blocker set for both, at the head that is being claimed |
| 3 | `libc.so.6` loads with no refused fixup of any covered type | `libc_does_not_load_yet_and_says_why` flips: `LibrarySet::load` succeeds on the pinned object, and the test names its sha256 rather than a refusal count |
| 4 | a call through each of libc's two ifunc slots returns what `qemu-aarch64` returns | a fixture that calls `memchr` and `strlen` through the slots the loader resolved, compared with the same call under `qemu-aarch64` |
| 5 | `netname2host` returns what `qemu-aarch64` returns for the same input, and fills the same bytes | a differential test: the same argument and buffer through the engine and under `qemu-aarch64`, the return value and the buffer both compared |
| 6 | a reader can run it in one command, and the number is measured at the head rather than typed | `barzek-run libc.so.6 netname2host <name>` prints the value `qemu-aarch64` prints; and the census runs in CI on every push, its step summary carrying the total, the share and the commit it checked out |

**Why step 1 comes before step 3.** They are independent mechanisms, and either order works for the work. The order is for the reader: step 1 is the one that can be tested with a fixture the tree owns, so it can land and be wrong cheaply, while step 3's test can only be written against a 2 MB object nobody can debug a refusal in.

**Why step 4 is not folded into step 3.** Loading libc and *calling through* what it built are different claims: the loader can resolve both ifunc slots and the engine still be unable to enter the address one returns. The two slots are named separately because they are the only two in the object, and a milestone that claimed "ifuncs work" off one would be claiming a family from a sample of one.

**What step 6's second half is not.** It is not a new job design. The job that certifies the rows at the tagged head was specified in #217 and has never been built; this step is where it gets built, because a share printed in a step summary beside the commit is the only form of that number that cannot go stale in a page.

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
