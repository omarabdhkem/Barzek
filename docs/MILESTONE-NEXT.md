# The next milestone: what the corpus says the engine is short of

**What this page is judged by.** One number: the share of functions the harness enters, runs and compares with `qemu-aarch64` and finds the same. Never the translate share. The functions this milestone is about already lower - the harness lowers 9,283 of the 9,325 it offers, 99.5%, before it tries to run any of them - so the translate number will barely move whatever is built next, and a milestone measured by it would look like progress while the share stood still.

**And the number that leads.** Of the 1,641 functions both engines answered in run 53165773023, 20 disagree with qemu. **1.2%.** Count the twelve the reference engine died on as the disagreements they are, and it is **1.9%** of the 1,653 that reached a verdict. When the engine is tried, it is nearly always right. Everything else on this page is about getting it tried: 7,630 of 9,325 functions fault before a comparison happens.

**A finding before the caveats, because it changes how to read every number below.** Until this week the report excluded the functions where the reference engine died, and the exclusion was invisible in the share: a reader saw a comparison total, a disagreement count and a "not compared" column, and nothing on the page said that every function in that column was one the engine had returned a value for and the reference had faulted on. That is the engine at its most wrong, set aside without a word, and the share was flattering because of it. It is counted now, as a named disagreement subclass, and the rate is printed over both populations when a run excludes anything, and once when it does not: 1.2% over the 1,641 functions both engines answered, 1.9% over the 1,653 that reached a verdict once the twelve deaths are counted as disagreements. The gap between the two rates is the size of the correction, not two different measurements.

The corpus share is 17.4% at that head - 17.4%, 17.3% and 17.4% at the three runs before it, which is the noise described below rather than a trend - and it is not a coverage claim, not a correctness claim about the functions that ran, and not comparable with a run at a different head until every function the reference dies on also faults in the engine. It measures how rarely the harness gets a function far enough to compare; the 1.2% measures how the engine does once it does.

**And the share cannot tell two mechanisms apart, which is why a second number sits beside it.** The same 17.4% was printed by a run that excluded twelve functions because the reference died on them and by a run that excluded none, 1621 of 9325 against 1622 of 9325, **one function and 0.01 percentage points apart**. In the first the engine had returned a value for those twelve and the reference faulted; in the second the engine faulted on eleven of them itself and the reference was never consulted. Two different answers to the question "does this program fault", one share, indistinguishable. A metric that cannot separate those is not the one to judge the milestone by on its own, so the fault-parity count is carried beside it: the number of functions the reference kills in every one of ten re-runs, which is the set the engine has to fault on before the share can be called a share of functions that work.

The twelve were the same twelve throughout - it was the oracle that came and went. The engine's fault on them was a defect in our code and was fixed; the reference's death on them was the runner's address randomization and was fixed by turning it off. Two causes, found one at a time, and only one of them was ours.

## The measurement, and the four times it was the instrument

The fault classes in run 53148064326, identical to the two runs before it and to every run since - the class table does not move between runs, only the exclusions do. That run is cited for the classes and a later one for the share, because the classes are a property of the corpus and the share is a property of a run:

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

**The reference engine dies on some functions, and it is right to.**

`qemu-aarch64` dies on signal 11 on a handful of functions per run. Those functions were excluded from the comparison, and the exclusion was doing something dishonest: the oracle is consulted only after the engine has returned, so every excluded function is one where **the engine returned a value and the reference died on the same bytes**. A function the engine answered and the reference faulted on is not an unmeasured function. It is a disagreement, and the most severe one there is, because the engine returned a value for a program that faults. Left in a "not compared" column it flattered the engine by exactly the cases where the engine was most wrong. It is counted now as a named disagreement subclass, and the rate is printed twice.

The count moves between runs at the same input set, and what moves is only the boundary:

| run | matched | differed | not compared | matched + not compared |
| --- | --- | --- | --- | --- |
| 53142757531 | 1622 | 20 | 11 | 1633 |
| 53144290549 | 1615 | 20 | 18 | 1633 |
| 53146687440 | 1620 | 20 | 13 | 1633 |
| 53148064326 | 1622 | 20 | 11 | 1633 |
| 53150581386 | 1621 | 20 | 12 | 1633 |
| 53154290358 | 1622 | 20 | 11 | 1633 |
| 53156238530 | 1621 | 20 | 12 | 1633 |
| 53158316716 | 1618 | 20 | 15 | 1633 |
| 53159273509 | 1621 | 20 | 12 | 1633 |
| 53165773023 | 1621 | 20 | 12 | 1633 |

One more run, 53152352953, produced no result at all: its apt step failed and the job stopped rather than publishing a share it had not measured.

Ten runs, and the two numbers that matter do not move in any of them. The disagreements are 20 in every run. The functions that matched plus the functions the reference killed are 1,633 in every run, so the functions that reached a verdict are 1,653 in every run. How many of those 1,653 both engines answered is that same boundary read the other way: 1,642 when eleven were killed, 1,641 when twelve were. All the boundary does is decide how many of the 1,653 are called agreement and how many are called death: eleven in the best runs, eighteen in the worst, and twelve in the run the rates are quoted from. That is a flicker of seven functions, 0.08 percentage points, and it is the resolution of the instrument. A baseline quoted while this is true is a baseline with a moving floor, and the report says so at the top of every run rather than burying the count in a column. A change that moves the share by more than 0.08pp is measurable here; a change that moves it by less is inside the noise and must not be claimed as progress. The unit-construction work is 43.9% of the losses, hundreds of times the floor, so its effect will be visible when it lands.

The ten libsqlite3 functions are excluded in every run, and an eleventh in some; libc contributes one or two, libstdc++ nought to two, libssl nought to three.

Runs are named by their id rather than by the head they ran on, because a pull request's merge ref disappears when the pull request merges and a reader could not check it afterwards. The printed share across these runs is 17.4%, 17.3%, 17.4%, 17.4%, 17.4%, and 17.4% for the five that followed.

**What the program does, and why the reference is the side that is right.**

Rebuild one of the excluded functions' images with the oracle's own `build()` (`_obstack_newchunk`, from the libc the oracle pins) and run it outside the corpus job, and it stops being a question about an instrument:

- `readelf -h` and `readelf -l`: entry `0x4009a000`, inside a single `PT_LOAD` at `0x40000000`, file offset `0x1000`, alignment `0x1000`. The image is well formed and the three structural checks the harness makes all pass.
- `qemu-aarch64-static ./img.elf`: `qemu: uncaught target signal 11`, twenty runs of twenty, under both qemu builds.
- `-strace`: five mappings at `0x4000000000`, a stack at `0x300000`, then `--- SIGSEGV {si_signo=SIGSEGV, si_code=1, si_addr=NULL} ---`. No syscall between the last mapping and the fault.
- `-d in_asm`: the translation log ends on the block `0x40099050: mov x0, x20` and `0x40099054: blr x2`, with nothing translated after it. The branch is the last thing the guest does, and it branches through a null function pointer it loaded out of the obstack the image hands the function.

So the guest dereferences a null pointer in the plainest way there is: it calls through a pointer that is null, qemu executes the call faithfully and dies at address zero, and the engine returned a value for the same program. The reference is not the broken instrument here.

**And the part of that which belongs to the input.** The pointer is the obstack's `chunkfun`, and the oracle's driver is what builds that struct, so part of what faults is the shape of the input rather than anything the engine did. That does not move the disagreement and it is not why the class is counted as one: the same bytes with the same input fault under the reference and returned a value under the engine, and a program that faults must fault in the engine too. An engine that answers a program which faults is wrong about the program, whatever made the program fault. This is written here rather than left for a reader to find, because a reader who finds it alone concludes the page oversold, and a reader who meets it with the answer attached sees a page that went looking for its own weak point.

**Four candidates, eliminated one at a time.** Each was a plausible way for the instrument to be at fault, and the order below is the order they were closed:

1. **A guest store outside the mapped regions.** The oracle re-runs each dead function with `-d guest_errors` and the log is empty every time; a store outside a mapped region leaves a line there. `__isnan` made this look decisive, because it takes its argument in a register and touches no memory and so cannot be dying on a guest access. It was not decisive, and the second candidate is why.
2. **A syscall, or the host.** `-strace` shows the guest dying with no syscall between its last mapping and the fault, and run 53159273509 recorded zero syscalls on both streams. A host `strace` says the same where `ptrace` is permitted, which is a developer's machine but not the runner: there it exits 1 with a `ptrace` error, and the report records that refusal with its return code rather than printing an empty trace. **The host half of this instrument will never be the evidence in CI**, so nobody should spend an hour wondering why it is always empty there; the guest trace is what the corpus job has.
3. **A malformed image.** The `readelf` checks above, on an image rebuilt outside the job: entry point, program headers and segment contents agree. The image is not the fault.
4. **The pinned qemu version.** The same image under qemu 8.2.2 (Ubuntu `8.2.2+ds-0ubuntu1.16`, deb sha256 `a8f4e6121b7d1710885ba00fdb1e5a8256fb396f12ade2da9ed8a3693ad6d1bd`, fetched by digest rather than from apt) dies in the same place, twenty runs of twenty, at the same `si_addr=NULL`. The pinned 7.2.22 dies identically. This is not a bug one release happens to have.

What is left after the four is the guest's own code, and an engine that answered it.

**The one that does not reproduce.** `__isnan` died once in CI and answers twenty runs of twenty locally, under both builds. Its death is environment-scoped until it is reproduced, and it is not counted as a second instance of the same defect. The retry count was raised to ten for exactly this reason: three retries cannot tell a function that always dies from one that dies once in a while, and a report that says "died" without a denominator invites the wrong conclusion.

**The ambiguous mass.** 42.2% of the losses cannot be attributed by this instrument at all. Until they can, any claim about where the engine is short is a claim about the other 58%.

## The milestone, in four slices

Each slice is separable: it has its own acceptance sentence, it can land alone, and none of them depends on a codespace being started.

**1. Unit construction.** Offer the harness units that carry their callees, so a call lands on a body the map covers. *Accepted when the `no body in the map` class falls and the share rises, with the input-set class unchanged* - if input-set moves, the units changed what the functions were given, not what they could reach.

**2. A second input set.** Hand functions real pointers in a second set and re-run the same corpus. *Accepted when the ambiguous class falls by the amount that moves into input-set and engine, and the totals reconcile without a clamp.* This is the slice that converts the largest unknown into two measurable numbers, and it is the only one that can price the rest.

**3. Faults the engine does not reproduce.** Eleven to fifteen functions per run are excluded because the reference died on them and the engine returned a value. Both qemu builds die in the same place on the same image, the image passes its structural checks, no syscall and no guest store is involved, and the last thing the guest does before dying is branch through a null function pointer. The program is one that faults and the engine is the side that is wrong: it answered a program that faults. *Accepted when every function the reference dies on either faults in the engine or is answered by the reference, and two consecutive runs at one head produce identical per-function outcomes* - which the names print added for this purpose makes checkable.

**4. The syscall surface.** Give the engine a supervisor-call path: the trap, the resume, and a host that answers. The resume loop belongs in `barzek-cli` and `native_bridge`, where a process actually runs a function and continues after a trap, and its tests belong there rather than in `runtime.rs` - a resume proved in a unit test of the runtime is a resume proved where nobody uses it. *Accepted when the engine-class losses that are supervisor calls fall, and the share rises by that amount.*

Slices 1 to 3 are instrument and coverage; slice 4 is the one the project has been calling the next milestone. The order above is the order the table supports, not the order of ambition.

## One question for the owner

**Does v1.1.0-beta ship without a host that answers supervisor calls?**

- **Yes.** Beta ships with the corpus share as its headline number and a named list of what a supervisor call does today. The release note says the engine runs translated code that does not trap to a host, and the syscall surface is v1.1.0. Slices 1 to 3 are the beta's content, and slice 4 opens the stable release.
- **No.** Beta waits for slice 4, and the release note says the engine answers supervisor calls and resumes. The beta moves out by the length of that slice, and everything in slices 1 to 3 lands before it.

The two branches differ in what the release note can claim, not in what gets built. The recommendation is **yes**: a beta whose instrument is stable and whose largest lever is measured is worth more than a beta that waits for a lever the instrument has only just learned to see.

## What would stop this rather than let it land unmeasured

- The oracle's crash rate grows with the change rather than staying flat.
- A function the reference faulted on is dropped from the share again instead of counted as a disagreement.
- The share rises while the input-set class falls - the units changed what functions were given.
- The ambiguous class is resolved by assumption rather than by the second input set.
- Any row of the class table places more losses than it has: the run fails rather than publishing, and a clamp is the thing that hid this once already.

## Constraints

Nothing in this plan depends on a codespace being started. Every number on this page is produced by the corpus job at a named head, and every claim about movement is a comparison of two such runs rather than of a run with a memory of one.
