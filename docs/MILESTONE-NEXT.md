# The next milestone: what the corpus says the engine is short of

**What this page is judged by.** One number: the share of functions the harness enters, runs and compares with `qemu-aarch64` and finds the same. Never the translate share. The functions this milestone is about already lower - the harness lowers 9,283 of the 9,325 it offers, 99.5%, before it tries to run any of them - so the translate number will barely move whatever is built next, and a milestone measured by it would look like progress while the share stood still.

**And the number that leads.** Of the 1,642 functions the harness got to run and compare at `a8c7429`, 20 disagree with qemu. **1.2%.** When the engine is tried, it is nearly always right. Everything else on this page is about getting it tried: 7,630 of 9,325 functions fault before a comparison happens.

The corpus share is 17.4% at that head - 17.4%, 17.3% and 17.4% at the three runs before it, which is the noise described below rather than a trend - and it is not a coverage claim, not a correctness claim about the functions that ran, and not comparable with a run at a different head until the reference engine stops dying on some of them. It measures how rarely the harness gets a function far enough to compare; the 1.2% measures how the engine does once it does.

## The measurement, and the four times it was the instrument

The fault classes at `a8c7429`, identical to `f13da03` and to the run before it - the class table does not move between runs, only the exclusions do:

```
library                input set        engine  no body in the map       harness     ambiguous  unclassified     of losses
libc.so.6                    144           268                 865             0          1007             0          2284
libz.so.1.3.1                  2             2                  17             0            11             0            32
libsqlite3.so.0.8.6          174             4                 534             0           334             0          1046
libssl.so.3                   47             0                 246             0            75             0           368
libstdc++.so.6.0.33          413             8                1707             0          1814             0          3942
corpus                       780           282                3369             0          3241             0          7672
```

That table is the fourth version of the same measurement, and the first three were wrong in ways that each looked like a finding about the engine:

| the number | what it said | what it was |
| --- | --- | --- |
| 7,630 unclassified of 7,672 | the classifier could not attribute the losses | the harness printed five classes per depth and the parser read two section headings |
| 3,609 unplaced | the harness counted faults it did not name | a class line with a colon in its reason was read as a bucket name and dropped |
| engine 42 of 9,325 (0.5%) | the syscall surface was not the lever | the colon bug was hiding 240 engine-class losses in libc alone |
| engine 28 in libc | libc's engine gap was small | it became 268 when the parse was fixed, and 282 with the call-target class split out |

The engine figure is now 282 of 7,672 losses, and it is better evidenced than the numbers before it rather than more trustworthy in itself: each correction moved it because the instrument changed, not because the engine did. Anyone quoting 42, or 28, is quoting a bug.

## What the losses actually are

- **no body in the map: 3,369 losses, 43.9%.** A call or branch to an address no region of the code map covers. The body was never offered to the engine, so this is neither an instruction it cannot encode nor the input set withholding memory: it is how a unit is built. `docs/MILESTONE-CORPUS-RUNS.md` already measures the funnel - 2,251 exported libc functions, 1,898 of those lower, **31 survive the requirement that their callees translate too**.
- **ambiguous: 3,241 losses, 42.2%.** A fault inside a region the guest was given, where a wild pointer from a garbage argument and a mis-translation produce the same address from outside. The instrument cannot tell them apart, and no arithmetic over regions will change that. **What would tell us is a second input set that hands functions real pointers**: a fault at an address the input actually supplied cannot be an input-set artifact. That is the argument for the second input set, and it is an argument about what we do not know rather than about a number.
- **input set: 780 losses, 10.2%.** A dereference of a pointer the fixed input never gave - the input set's shape, not the engine's.
- **engine: 282 losses, 3.7%.** An instruction or mechanism the engine lacks. This is where the syscall surface lives, and it is a tenth the size of the class above it.

**Where the syscall surface sits, in one line:** the thing this project has been treating as the next lever is 3.7% of the losses, and the largest class is a call to a body the map does not have.

## What the share is not yet

Two things stand between this table and a baseline.

**The reference engine dies on some functions.** `qemu-aarch64` exits with a segfault - `qemu exited -11` - on a handful of functions per run, and those functions are excluded from the comparison rather than measured. It is not simply a broken tool: the oracle is consulted only after the engine has returned, so every excluded function is one where **the engine returned a value and the reference engine died on the same bytes**. That is a behavioural difference, and whether it is the engine being more permissive than the machine or the oracle's driver failing is not yet established - it is the first question slice 3 answers. The count moves between runs at the same input set:

| head | matched | not compared | libc | libz | sqlite3 | libssl | libstdc++ |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `81f96f1` | 1622 | 11 | 1 | 0 | 10 | 0 | 0 |
| `f13da03` | 1615 | 18 | 2 | 1 | 11 | 3 | 1 |
| `027cec9` | 1620 | 13 | 1 | 0 | 10 | 0 | 2 |
| `a8c7429` | 1622 | 11 | 1 | 0 | 10 | 0 | 0 |

The printed share across those four runs is 17.4%, 17.3%, 17.4%, 17.4%. The ten libsqlite3 functions are excluded in every run; libc contributes one or two, libstdc++ nought to two, libssl nought to three. So the floor is about eleven functions and the drift above it is up to seven.

So the share varies by about seven functions, 0.08 percentage points, and the exclusions are not a fixed list. A baseline quoted while this is true is a baseline with a moving floor, and the report now says so at the top when it happens rather than burying the count in a column.

**That 0.08 percentage points is the resolution of the instrument, and it is worth stating as a fact rather than a caveat.** A change that moves the share by more than 0.08pp is measurable here; a change that moves it by less is inside the noise and must not be claimed as progress. The unit-construction work is 43.9% of the losses, hundreds of times the floor, so its effect will be visible when it lands. What removes the floor is the oracle fix, and it is in hand rather than hypothetical: the crash block prints the reason and the functions at the top of every run, so the next two runs at one head establish whether the excluded set is fixed or moving.

**The ambiguous mass.** 42.2% of the losses cannot be attributed by this instrument at all. Until they can, any claim about where the engine is short is a claim about the other 58%.

## The milestone, in four slices

Each slice is separable: it has its own acceptance sentence, it can land alone, and none of them depends on a codespace being started.

**1. Unit construction.** Offer the harness units that carry their callees, so a call lands on a body the map covers. *Accepted when the `no body in the map` class falls and the share rises, with the input-set class unchanged* - if input-set moves, the units changed what the functions were given, not what they could reach.

**2. A second input set.** Hand functions real pointers in a second set and re-run the same corpus. *Accepted when the ambiguous class falls by the amount that moves into input-set and engine, and the totals reconcile without a clamp.* This is the slice that converts the largest unknown into two measurable numbers, and it is the only one that can price the rest.

**3. Where the engine and the reference disagree about whether the program runs.** Eleven functions are excluded because the reference engine died on them and the engine returned a value - the engine's child did not die, or the function would never have reached the oracle. Either the engine accepts a store the guest would fault on, or the oracle's driver dies for its own reason; nothing yet says which. The first step is to make the child report whether a store landed outside the mapped regions before it returned, which turns "the engine returned" into "the engine returned having written at X". *Accepted when, for every function the reference dies on, the engine either dies the same way or the store that killed the reference is shown to be one the engine accepts* - and, separately, when two consecutive runs at one head produce identical per-function outcomes, which the names print added for this purpose makes checkable.

**4. The syscall surface.** Give the engine a supervisor-call path: the trap, the resume, and a host that answers. The resume loop belongs in `barzek-cli` and `native_bridge`, where a process actually runs a function and continues after a trap, and its tests belong there rather than in `runtime.rs` - a resume proved in a unit test of the runtime is a resume proved where nobody uses it. *Accepted when the engine-class losses that are supervisor calls fall, and the share rises by that amount.*

Slices 1 to 3 are instrument and coverage; slice 4 is the one the project has been calling the next milestone. The order above is the order the table supports, not the order of ambition.

## One question for the owner

**Does v1.1.0-beta ship without a host that answers supervisor calls?**

- **Yes.** Beta ships with the corpus share as its headline number and a named list of what a supervisor call does today. The release note says the engine runs translated code that does not trap to a host, and the syscall surface is v1.1.0. Slices 1 to 3 are the beta's content, and slice 4 opens the stable release.
- **No.** Beta waits for slice 4, and the release note says the engine answers supervisor calls and resumes. The beta moves out by the length of that slice, and everything in slices 1 to 3 lands before it.

The two branches differ in what the release note can claim, not in what gets built. The recommendation is **yes**: a beta whose instrument is stable and whose largest lever is measured is worth more than a beta that waits for a lever the instrument has only just learned to see.

## What would stop this rather than let it land unmeasured

- The oracle's crash rate grows with the change rather than staying flat.
- The share rises while the input-set class falls - the units changed what functions were given.
- The ambiguous class is resolved by assumption rather than by the second input set.
- Any row of the class table places more losses than it has: the run fails rather than publishing, and a clamp is the thing that hid this once already.

## Constraints

Nothing in this plan depends on a codespace being started. Every number on this page is produced by the corpus job at a named head, and every claim about movement is a comparison of two such runs rather than of a run with a memory of one.
