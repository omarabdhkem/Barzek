# Running the project while the owner is away

**Written 26 December 2026, before he left. Revised three times the same night:
after the reviewer ran the first item and could not finish it, after the owner's
release-boundary instruction, and after the instrument was taught to see the
callee and the queue's arithmetic did not survive the measurement.** Every state
below was read from the repository or a tool on that date, and each one names
where.

## Goal

One question, answered so that a reader can check it afterwards: **what happens
between the owner leaving and the next thing that needs him, and how would
somebody confirm it happened that way rather than trusting this page?**

The answer: the queue below runs in that order, each item with a criterion fixed
before its work started; eight kinds of decision are taken without him and seven
wait for him; six conditions stop a line of work and are recorded rather than
absorbed; he gets one short report in the scoreboard issue when he is back; and
the loop is driven by the agents' own reports, with a four-hour net and a daily
read of the repository. The loop does not end at a release either: shipping is a
row in the scoreboard, not an ending, and section 8 says what happens at the
boundary.

## What exists today, and the thing that is wrong with it

| fact | state | read from |
| --- | --- | --- |
| `main` | `247ec72`, "Merge pull request #97" | `git fetch origin refs/heads/main:refs/remotes/origin/main`, `git rev-parse` |
| The docs PRs | **merged**: #95 (`d0ac7d4`), #94 (`9ebd949`), #93 (`a185c8d`), #98 (`b54ab7e`), #97 (`247ec72`) | `git log --oneline origin/main` |
| M3, inter-function calls | **part landed, not met**: #91 merged (`d8fb7d8`) and `docs/CALLS.md` is on `main`; by the milestone's own done-when the milestone is not met | `git log --oneline origin/main`, `docs/CALLS.md` |
| The instrument, after the fix | at `d8fb7d8` the old tool gives **1,291 of 9,325** and the new tool **1,292**; the unit now contains the callee and the tool states which unit it built | the writer, measured 26 December 2026; not yet in `docs/COVERAGE.md` on `main`, which still carries 1,291 and the old cause table |
| Where the direct calls go | 35,019 direct calls across exported functions, in three kinds: **24,890 (71.1%) to a PLT stub ending in `br x17`**, refused as an indirect branch; **6,349 (18.1%) to code in `.text` the symbol table does not name**, which is 1,118 distinct addresses and none of them gets a guessed extent; **3,780 (10.8%) to an exported function whose body can be included** | the writer, measured 26 December 2026 |
| What the callee unit bought | of the 2,193 functions whose only cause was a call, **one** lowers once its callee is present; 363 re-attribute to a blocker inside the callee; the call cause is **1,829 sole** | the writer, 26 December 2026 |
| What the cause table did | affected counts, old tool to new: branch-outside 2,328 to 2,537, indirect 828 to 992, bitfield 730 to 952, system call 190 to 495, pair 286 to 335 | the writer, 26 December 2026 |
| A call into a body that starts below the caller | **refused, and it is a translator defect, not a filter**: `translator.rs:259` computes the target as `(index as i64) * 4 + displacement`, body-relative, rejects it when negative, then tests `has_address(base + target)`; the same arithmetic is at `:401` in block discovery and at `:1159` in the fixup, where `base + target` as `u64` overflows. `libc.so.6`'s `cnd_init` (0x8fa00) calling `pthread_cond_init` (0x84e60) prints as -0xaba0, and `wcscspn` (0xa73a0) calling `wcschr` (0xa6540) as -0xe60. The scan judged both correctly: the target is inside the image and inside the unit | the reviewer, traced 26 December 2026; two corpus functions |
| M3's floor | 4,663 of 9,325, 50.0%, fixed before the work, and M3 is defined over all three call causes, not the direct call alone (`docs/CALLS.md:12-15`, `:23`); the corrected attribution makes the same work larger, measured on affected counts - branch 2,328 to 2,537, indirect 828 to 992 - while the sole-cause count for indirect fell, 291 to 281 | `docs/CALLS.md`, the measurement above |
| M3b's criterion | **restated by decision, 26 December 2026**: old 389 sole, new 345 sole, because the instrument change at `d8fb7d8` re-attributed causes; `docs/ROADMAP.md` M3b carries the new number and the old one beside it | `docs/ROADMAP.md`, the measurement above |
| The only speed number | 13.29x native, on one synthetic array sum, on a GitHub Actions `ubuntu-latest` runner; the native reference alone moved 1.50x between hosts, so it does not travel. **Not a translation number:** the timed path includes a fresh 64 KiB guest-memory allocation per call (`create_translated_trampoline` to `translated_guest_memory`, `DEFAULT_STACK_SIZE`), which the interpreter does not pay, and the `-O2` reference is probably vectorised (0.243 ns per element is about 0.75 cycles) | `docs/BENCHMARKS.md`, the arithmetic, and `translated_trampoline_allocates_fresh_guest_memory_per_call` |
| Branch protection on `main` | pull request required, three required checks, administrators included, **zero required approvals** | rule 88366435, recorded in `docs/OWNER.md` |
| Codespaces | exhausted until the period rolls on 1 January; a Rust toolchain installs per sandbox | `docs/OWNER.md`, verified 26 December 2026 |

**The number did not go stale: it stayed put while the code moved 82 commits, and
then the instrument was taught to see and the answer was one function.** 1,291 to
1,292. The blind spot was `word_causes` pushing `CAUSE_CALL_OUTSIDE` for any `BL`
whose target lay outside the function's own size, without asking the translator
(`crates/proxy-bridge/examples/real_coverage.rs:560`), so the harness counted a
call as a cause before it asked whether the engine still refused it. Fixing that
was worth one function. It was worth much more than one function in understanding,
which is what the rest of this page now rests on.

That is why the queue started with the instrument rather than with the milestone.

**The call row's premise was wrong, and it is left here rather than quietly
replaced.** An earlier version of this page said the call work would take the share
from 1,291 to 3,484, 37.4%, by adding the 2,193 functions whose only cause was a
call (`docs/CALLS.md:12-15`). That was arithmetic over an instrument that could not
see the callee, and it assumed that including a callee makes a call pay. The
measurement says otherwise: of those 2,193, exactly one lowers once its callee is
present, 363 turn out to be blocked by something inside the callee, and 1,829
remain blocked on the call itself. 1,292 plus 1,829 is 3,121, 33.5% - the call
cause alone, which is not what M3 is, so that number is not a ceiling on the
milestone.

**Why the unit was not the whole story.** The direct calls go to three kinds of
target. 24,890 of 35,019, 71.1%, reach a PLT stub that ends in `br x17`; a stub is an
indirect branch, the translator refuses those, and no amount of including the callee
reaches the function on the other side of it. That is the binding constraint on every
call row, and it is why the indirect work comes before them below. 6,349, 18.1%,
reach code in `.text` the symbol table does not name - 1,118 distinct addresses, and
none of them gets a guessed extent - so there is no body to include until a symbol
source exists. 3,780, 10.8%, reach an exported function whose body can be included,
which is what the callee unit was built for.

**The first version of this census had a fourth line, and it was not a kind.** It
listed 1,359 calls to 73 distinct addresses outside the window from the lowest
exported function start to the highest exported function end. That is a window drawn
around a target, not a kind of target: those 73 addresses are the same engine case as
the 6,349, split off by a bucket boundary rather than by anything about the engine.
Written as three kinds the census adds up - 24,890 plus 6,349 plus 3,780 is 35,019 -
and the sentence is kept here because it is what keeps the next census honest.

**What unit the harness builds is part of the measurement.** A unit containing the
callee answers `BL` and only `BL`; a per-library unit answers something else. The
row 0 PR states its unit in the description and in the tool's own output, and the
scoreboard repeats it beside the number - which is how the population above became
visible at all: once the tool said what it had built, the calls it still refused
could be counted by where they went.

**A parser that cannot parse must fail, not default.** On 30 December the fault
classifier read `fault on a guest memory access at 0xADDR, at 0xPC`, kept the
trailing comma, failed to parse the address, and counted the failure as zero. The
run reported 1,597 null-pointer faults out of a punctuation mark, and the number
was plausible enough that the director built a hypothesis on it and the writer
built a plan on it. That is the worst kind of wrong number: not obviously broken,
confidently wrong. The classifier now returns a bucket of its own for an address it
could not parse - "a harness parser failure, not a fault class" - so the next one
shows up as its own line instead of hiding inside a real cause, and a fallback
value in a measurement is treated as a defect in the instrument rather than a
convenience.

**Where an address falls is arithmetic, not a judgement.** Every memory fault is
classified against the regions the guest was actually given - the image, the input
region, the stack, the thread pointer's page - and the class is attached to the
fault where the memory is still in hand. A fault in a region the guest has is the
harness's boundary made visible; only a fault in none of them can be the engine's.
The same rule applies one level up: the input set is hashed and printed beside the
corpus identity, because a fixed argument set that can change silently is the
corpus pin's failure in a different place.

## 1. The queue

In order. "Next action" is one line a person could start on; "done" is what a
reader checks, not what the worker claims.

| # | item | next action | done when |
| --- | --- | --- | --- |
| 0 | Teach the instrument to see calls | **done**: the harness translates a unit containing the callee and states the unit in its output | satisfied at `d8fb7d8`: 1,292 against the old tool's 1,291, with the unit stated in the tool's own output |
| 0b | Restate the baseline | **settled**: the new harness does not compile at `5474966`, because `TranslationUnit` and `translate_unit` landed in `d8fb7d8`, which is not an ancestor of that tree | both baselines are recorded at `d8fb7d8`, each labelled with its tool, and `5474966` keeps the old tool's number, labelled as the old tool's |
| 0c | A call into a body below the caller | fix the target arithmetic in `crates/translation-core/src/translator.rs` at `:259`, `:401` and `:1159`: a call's target is the callee's address minus the caller's base, so any body that starts below the caller's base is refused today. It shipped in #91 and the instrument change is what found it | **a call into a body whose base sits below the caller's base translates and runs**, and a branch to another body is treated as a boundary in both directions; the test is `cross_function_return.rs`'s existing fixture with the two addresses swapped, caller at 0x1100 and callee at 0x1000, which is the test that would have caught it - every fixture there puts the callee at 0x1100 above the caller at 0x1000, which is why 194 green tests missed it. The reviewer built the fix in a scratch copy, six lines, and ran all five cases through the real path, so the row is achievable rather than aspirational; `libc.so.6`'s `cnd_init` and `wcscspn` lower, and the count is not this row's measure - the symptom is two functions, the defect is every call into a lower-based body |
| 1 | The PLT stub, and the indirect branch it needs | add `(library, symbol, offset, cause set)` per blocked function to `blocker-report.json` first, so the population can be named as a set (`docs/CALLS.md` step 3); then make a call through a PLT stub reach its target, because 24,890 of 35,019 direct calls land on a stub ending in `br x17`, refused as an indirect branch today | **the share is at least the share at this row's start plus N**, where N is the functions whose only remaining cause is the stub, read from the per-function report and fixed before the work starts (N is at most the 992 affected); and one call through a stub reaches the function the stub stands for, checked against `qemu-aarch64` |
| 2 | The out-of-function branch remainder | translate a branch whose target lies outside the body: the code map, on-demand translation, the return rule, refusal outside the image (`docs/CALLS.md` step 2) | the second largest affected cause, 2,537 - behind the call cause's 5,022 - falls, and every function in it that did not lower is named with its remaining cause |
| 3 | The call remainder | what is left of the call cause after row 1: 1,829 functions whose only cause is a call, and 6,349 calls to 1,118 addresses in `.text` with no named body | **the share is at least the share at this row's start plus M**, where M is the functions in the 1,829 whose callee translates, read from the per-function report and fixed before the work starts; every one of the 1,829 that does not lower is named with what still blocks it, and the unnamed-address population has an answer - a symbol source, or a recorded decision that those calls stay refused |
| 4 | Measure M3 | run the harness at the head that contains rows 1 to 3 | the share is published at a commit containing rows 1 to 3, with the tool that produced it and the unit it built; the number the scoreboard then carries is that one, and nothing here restates 4,663 |
| 5 | M3b, the bitfield family | work the steps in `docs/BITFIELD.md` | the report shows the bitfield cause, 952 affected and 345 sole, falling by at least 345 functions, function by function, and no function that translated at the branch point stopped translating. **345 is the restated floor**: M3b's criterion was 389 under the previous instrument, and the change re-attributed causes, so the number is restated by decision in `docs/ROADMAP.md` rather than reused |
| 6 | M4, a syscall surface | write the specification the way M3b was written, then implement it | a guest calling each supported number returns what the host call returns through the same trap path, an unsupported number returns a named error, and the system-call cause, 495 affected, falls by the number the work names |
| 7 | M5, TLS in the models the corpus uses | implement initial-exec, then `TLSDESC` | `libstdc++` loads with no refused fixup of a type the sequence covers, a function reading and writing a thread-local through a `TLSDESC` descriptor returns what `qemu-aarch64` returns, and an initial-exec value survives a call boundary |
| 8 | M5b, ifunc resolvers | implement `R_AARCH64_IRELATIVE` per its section in `docs/ROADMAP.md` | `libc.so.6` loads with no refused fixup of a covered type, and a call through each of the `memchr` and `strlen` slots returns what `qemu-aarch64` returns, with the ordering fixture green |
| 9 | M6b, the run-share harness | build the control library and the two halves of the harness | the harness reports the control library running, attempts every function the coverage harness counts, and publishes a share per library and for the corpus with its commit |
| 10 | The benchmark suite | an **instrument** row, not an optimisation row: adopt BTBench - the binary-translation suite published at ISPASS 2024, with a working implementation at `github.com/rrwhx/btbench` whose `btbench.py` takes a command prefix so a translator is run by passing its invocation, over workload groups `c`, `cpp`, `go`, `js`, `php`, `php_jit`, `python`, `rust`, `jit` and `no_jit` - unless a stated reason rules it out, and measure the native denominator on the same machine in the same run | the suite's output states each workload, the native denominator measured beside it, and the commit - so a later change is compared against a record rather than a memory - and the published figure is in a unit the other engines publish in, not one synthetic case |
| 11 | The bench record | an **instrument** row: every benchmark run writes a machine-readable record carrying the commit, the CPU model, the core count, the kernel and the rustc beside the numbers, and the published table is generated from the most recent records rather than typed by hand | no published number is separated from its machine: the table in `docs/BENCHMARKS.md` is generated from records, and a record missing any of the five fields is a failed run rather than a number |
| 12 | The claims register | an **instrument** row for the research the owner has directed half the effort to: one data file where every claim the project rests on is one entry, marked quoted, derived or inference, with a source URL, retrieval time, a hash of the fetched bytes, a locator and a short excerpt - and for measurements the workload and the host | the field table and the research document are generated from the register, so a claim and its presentation cannot disagree; the reviewer fills a dispute field with its own evidence rather than deleting an entry; and a claim not re-verified in ninety days fails the gate instead of rotting quietly |
| 13 | The timed path | an **instrument** row and the first speed row: take the per-call guest-memory allocation out of the timed path. `create_translated_trampoline` calls `translated_guest_memory`, which builds a fresh 64 KiB `GuestMemory` (`DEFAULT_STACK_SIZE`) and frees it on every call, while the block uses caller-owned memory anyway | a benchmark run's timed path contains no allocation the translated block does not use, and the interpreter and the translator are timed on the same terms. About a day's work, and it comes before any codegen row because every speed number is downstream of it |
| 14 | M6, register allocation and the speed work | measure first, then change the allocator if the measurement says allocation is where the gap is. One candidate is named for the speed gap: **HQEMU** runs the translator and the optimiser on separate threads and cores, taking translation cost off the guest's critical path - a 2012 design on multicore x86, and its payoff depends on how much of 13.29 is translation rather than execution, which row 10 is what tells us | the criterion is the one `docs/ROADMAP.md`'s M6 section states, not a second one: a fixed mapping of the six registers this engine can pin, measured on a workload that is not the five-instruction fixture, published as instructions and time at one head with the command. The fixture cannot be the measure - #174 cut the stream by 53.2% there and moved nothing measurable - and a win inside the 1.0x to 1.6x band's noise replaces the milestone with the finding |
| 15 | M7, the library runs unmodified | re-prove the beta's demonstration on the stable's code and publish the corpus-wide share | the named library and the named function that calls another return what `qemu-aarch64` returns, and the share is published with its commit |

**Why the instrument came before the milestone.** M3's criterion is 4,663
functions, and the only tool that could produce a number for it could not see the
thing M3 did. Measuring with it would have reported the old figure, or invited
somebody to restate the criterion in the number the old tool could produce, and that
is lowering a pass condition to fit an instrument, which section 5 forbids. So the
tool was fixed first and the baseline restated, so that a change in the tool shows
up as a change in the tool rather than as progress in the engine. The fix bought one
function and the table the queue below is now built on, which is the better of the
two returns.

**A change to the measuring tool is its own pull request.** No number is compared
across a tool change until the baseline has been restated with the new tool, and
both baselines - the old tool's and the new tool's, at the same commit - are
recorded in `docs/COVERAGE.md` with the tool that produced each. Without that rule
a tool change and an engine change become one number moving, and nobody can say
which one did it.

**Every done-when in the table above is derived from a cause table the instrument
produced.** No row's floor is a subtraction over two numbers the tool could not see;
each names the population the report measures, and the report names the functions in
it. That is the rule this page broke once, in the premise paragraph at the top, and
it is the reason row 0 came first rather than being assumed away.

**Two of those floors are numbers fixed at the row's start, and that is the only
honest form for them.** Rows 1 and 3 name a population - 992 affected by the stub,
1,829 whose only cause is a call - but the part of it the work actually unblocks is
not known in advance, because a caller whose callee does not translate stays blocked
whatever the call mechanism does. So N and M are read from the per-function report
when the row opens, before its work starts, and the row must move the share by that
number. Writing them as a figure today would be the same subtraction over functions
nobody has examined yet that the premise paragraph had to retract.

**The binding constraint is the PLT stub, not the branch remainder.** The largest
affected cause in the measured table is the call cause at 5,022, and the branch
remainder is second at 2,537. The branch remainder is row 2 rather than row 1
because size is not precedence: until a stub can be entered, 71% of the direct calls
cannot pay whatever else is built, so the indirect row is what lets the call row
move at all.

**Row 0c is early because the size of the symptom is not the size of the defect.**
It costs two functions in this corpus, which would put it near the bottom of a table
ordered by count. But the defect is directional: every call into a body whose base
sits below the caller's base is refused, and the corpus shows two only because of
where its bodies happen to sit. It shipped in #91, and the instrument change is what
found it - which is the honest account of how a directional assumption survived a
merged pull request with 194 green tests: the fixture put the callee above the
caller.

**Row 10 is an instrument row, and it is there because the speed goal has no
instrument.** This project's own numbers are owned by `docs/SCOREBOARD.md`, which carries
each with its commit and its host, and they appear here with the same labels because the
argument needs them. Numbers from other projects are cited where they are published, with
a locator, and a figure without one does not appear in this page at all.

The only published speed number of this project's own is **13.29x native on one synthetic
array sum, measured at `876bafd` on a GitHub Actions `ubuntu-latest` runner**
(`docs/BENCHMARKS.md`) - a worst case for per-block overhead, and 7.5% of native. The
closest published number in this direction, AArch64 guest on an x86-64 host, is mc2llvm
(ICPP-W 2019) at 47% of natively compiled x86-64 on statically translated EEMBC and 24.5%
on dynamically translated SPEC CINT2006 - and the 24.5% is stated in that paper's abstract
with no CINT2006 table in the body. Rosetta 2 on Apple silicon is not evidence here and
no number from it is quoted on this page: a substantial part of what it achieves is
bought in hardware Apple controls.

**The target is a distribution, not a number.** Digitalis's table
(`docs/benchmark-results.md` in the Digitalis repository, not this one, run
`20261019-230410`) carries ten rows with a native baseline, and translated as a share of native they run from **15.6% to 74.2%
with a median of 28.7%**. The spread is the information: the same translator in the
same run is 74% of native on `bcrypt` and 16% on `pcre2`, so the cost tracks code
shape. A single target number would hide exactly the thing this project most needs to
know, so the page records the distribution and the reason for the spread rather than a
bar set on someone else's architecture.

**Those numbers are not points on one scale, and the sentence that joins them has to
say so.** mc2llvm's 24.5% is SPEC CINT2006 on an Intel i7-6700, dynamically
translated, against a natively compiled x86-64 binary; this project's 13.29 times
native is an array-sum microbenchmark on a GitHub Actions runner; and the Digitalis
distribution is a third measurement again. Worse, the 24.5%
appears in mc2llvm's abstract and nowhere else - Figure 12 covers CFP2006 only, and
the body carries no CINT2006 table or figure - so it is the paper's own abstract claim
rather than a measured table entry, and a reader who goes looking for the table will
find nothing. The row says that rather than presenting it as a table value.

**Both of this project's speed numbers are contaminated, and the page says so.**
`create_translated_trampoline` calls `translated_guest_memory`, which calls
`GuestMemory::new` and `Box::new` on every call and frees it afterwards, with
`DEFAULT_STACK_SIZE` at 64 KiB; the benchmark's wrapper substitutes the memory pointer
into the `GuestContext` only while the block runs, so the block uses caller-owned memory
and the allocation still happens inside the timed path. The test
`translated_trampoline_allocates_fresh_guest_memory_per_call` says so in its name, and
the interpreter path pays none of it. So 13.29 is not a translation number, 7.5% is not
this project's starting point, and 1.84 - 6.100598 microseconds interpreter against
3.314313 translator in the same run on the same host, which is 1.841 and matches the
file's derived rows - is a **lower bound** on the translator's advantage rather than a
measurement of it. The 13.29 should also never be quoted as a speedup:
`docs/BENCHMARKS.md` itself warns that the third column's lower ratios are a host
effect.

**The first moves, in the order the evidence puts them.**
1. **Take the per-call allocation out of the timed path.** About a day's work, and it
   comes before any codegen row, because a measurement whose timed path includes an
   allocation the work does not use is not a measurement - and every number the speed
   work steers by is downstream of this one.
2. **Find what makes a single-pass translator 15 to 60 times faster than an
   interpreter.** Digitalis's rungs are measured in that same results file: interpreter to lite is 14.9x to
   63.5x, and lite to a second gear is 1.0x to 1.6x on real workloads. This project is
   at 1.84x over its own interpreter, so what it is missing is not an optimiser - it is
   whatever carries the first gear. That is the order of magnitude, and it sits before
   any of the moves below.
3. **Block chaining, and a guest-to-host address map.** Near zero on the current
   fixture and an order of magnitude on real code - and the same missing piece that
   leaves `BR` and `BLR` unsupported.
4. **Register allocation, first-tier work: registers in host registers inside a
   block, spilling the rest.** A fixed mapping of a few registers inside a block is
   what Digitalis's lite allocator already does; the second tier's allocation is SSA,
   global linear scan and loop hoisting, which is a different investment. Bounded by
   the measured 1.0x to 1.6x, quoted as the bound on the optimising tier rather than as
   a prediction for this engine's first tier, and not by the 3 to 3.5x this page
   predicted earlier from architecture alone: that figure was an estimate about how
   much per-block overhead could be removed, not a rung anyone measured, and the
   register-allocation row in `docs/SPEED_GAP.md` carries the dated withdrawal. The
   premise still needs correcting before the work starts - the host is register-poor,
   15 allocatable general registers against the guest's 31, so the win is that the
   engine uses none of them today, not that there is room - and the registers this
   engine can actually pin are six, set by the `call *%r11` constraint under System V.

After those: flag residency, small on this fixture because the loop branches on `CBZ`
and moderate on real integer code; then region shaping from measured edges at gear-up
rather than a plain invocation count, copying Dynamo literally, which crossed calls and
returns where these regions end at calls.

**The headline internal metric is translator over interpreter, not over native.** It
needs no new machine and cannot be flattered by a vectorised native baseline. This
translator is **1.84 times** its own interpreter - a lower bound, for the reason above
- against a measured first-gear rung of 14.9x to 63.5x. A translator that beats its own
interpreter by less than twice is still paying per-instruction costs, so the first gear
is what is missing, and that dimensionless ratio is the first number to move.

**The suite is BTBench before it is anything invented, and it already exists in
runnable form.** The paper is the argument - CPU benchmarks measure inner loops and
therefore hide the overheads that matter to a translator, translation cost and
code-cache lookup - and the repository is the implementation: `github.com/rrwhx/btbench`,
Apache-2.0, `btbench.py` taking a command prefix so any translator is run by passing
its invocation, with workloads grouped by language. Two caveats belong in the row
rather than in a later surprise: it is a small project - last pushed October 2024 and
marked "under updating" - so adopting it may mean contributing the workloads it lacks
rather than consuming it, and its groups
include dynamic-language runtimes this engine has no story for yet. A suite invented
here would be shaped by what the engine already does well, which is the wrong shape
for a measurement; adopting one is the row's first choice, and inventing is what
happens only if a stated reason rules it out.

So the row is placed immediately before M6, whose own next action is "measure first",
because a measurement whose unit and workload are unstated is not a number. The
owner's goal for the product - faster than the phone it came from - is a speed claim
the project currently cannot support or refute, and the queue owes the instrument
rather than the argument.

**Rows 11 and 12 are instrument rows, and the evidence for each is a defect this
project has already produced.** The bench record exists because a number was published
with no machine attached: the v0.9.0 row was mislabelled as a runner measurement and
corrected by hand, and a number separated from its machine is the same defect as a
number separated from its tool - which is the defect the rest of this page was written
to stop. The claims register exists because half the effort now goes to research and to
research method rather than to reading, and because tonight's failures were claims
living in more than one place: 389 and 345, 2,537 and 5,022. A register with a source,
a hash and a retrieval time is what makes a claim checkable rather than remembered, and
generating the field table from it is what stops a claim and its presentation from
disagreeing. The research role's estimate is **roughly half a day of the writer's time
for both together**, and that is the number the rows carry so nobody is surprised.

**A row that misses its own floor is not done, and it is worked on.** It is built
and short, which is neither a milestone nor an unbuilt row: the answer is more work
on the same row, never a message to him. Only a milestone whose rows are all done
and still under its floor is a defect that goes on his list.

**A milestone that lands below its floor is not a stop.** It is a defect that
changes what the milestone means, so it goes on his list, and the queue continues
with whatever does not depend on it. The alternative - stopping the project at the
first number under a bar - is how a plan meant to run for a day lasts a week. The
order of the table is what keeps this rule apart from a partial milestone: a run
short because a row above it is unbuilt is a part of M3 landed, not a milestone that
failed, and the rows' own done-whens are what tell the two apart.

**The corrected attribution changes how much the same work moves, and that is all
it changes.** An earlier draft of this page put a question on his list: whether M3's
floor of 4,663 was set on arithmetic that no longer holds, or whether the PLT and
cross-library work belonged inside M3 rather than after it. That question was wrong
twice. `docs/CALLS.md` already defines M3 over all three call causes, so the work was
inside M3 before the question was asked: there was no decision, only the milestone
restated. And the corrected attribution makes that same work larger, not smaller: the
affected counts rose, branch 2,328 to 2,537 and indirect 828 to 992, while the
sole-cause counts moved the other way, indirect 291 to 281, because 363 functions
that looked like call work turned out to be blocked inside the callee. The rows are
larger and the floor is easier to reach, not unreachable. The conclusion came from a number read through the
instrument it was meant to correct, which is the mistake the rule above exists to
prevent. Nothing goes on his list. If a question exists later it is whether the bar
should rise, and that is not being asked now.

**The queue does not end at its last row.** The ten milestones are the floor of the
release, not the whole of it, and `docs/ROADMAP.md` carries the order for what
comes after: a real program runs, then speed, then the bridge interface on the
engine's own terms, then whatever earns its place by a measured number. Each new item enters this table the
same way, with a criterion fixed before its branch opens. The table does not stop
at a release either; section 8 says what happens at the boundary.

## 2. What is decided without him, and what waits

Cases, not categories, so a reader can point at one and say whether the rule
covered it.

**Decided by the agents, and recorded at once:**

| case | who decides | what is recorded, and where |
| --- | --- | --- |
| `main` is red | revert first, investigate after; the director decides | the revert's sha and a note in #87 naming what was reverted and why |
| A published criterion is found wrong | the director | a decision naming the old number, the new one and the reason, in the document that carries it and in #87; never an edit in place. The M1 applied count corrected by #98 is the first instance, and both halves are owed: the document's number and a #87 comment |
| A measuring tool changes | the director, as its own PR | both baselines at the restatement commit, in `docs/COVERAGE.md`, each labelled with its tool |
| Two implementations both meet a criterion | the director | the choice and its reason in the PR body, so the next reader knows why the other one lost |
| A superseded PR is closed | the director | a closing comment that names what supersedes it |
| A new milestone is added to the queue | the director | a row, a subsection and a criterion, with the date; frozen when its branch opens |
| A release boundary is reached | the director drafts the next release's milestone list by the same rule as this one's, every criterion dated, and puts it in `docs/ROADMAP.md` | the draft, the date it was written, and each criterion with its number and the tool that produces it; the release itself waits for him |
| A branch is deleted | the director, and only if its work is merged | the merge commit that contains it |

**Waits for him, and is written down so he can do it in one batch:**

| case | why it waits |
| --- | --- |
| A release, a tag, or publishing artifacts | the charter reserves releases to him, and a tag cannot be untagged without lying to everyone who fetched it |
| A change of mission or scope, including renaming and the licence | reserved to him |
| Anything that costs money | reserved to him |
| Deleting a branch with unmerged work, or any data | reserved to him; the work is not recoverable from the merge history |
| Anything needing his second factor: approvals on `main`, private vulnerability reporting, account or security settings | his credentials; `docs/OWNER.md` carries the list and what each one takes |
| A defect that changes what a milestone means, including a milestone that lands below its floor | it is a scope decision wearing a bug's clothes |
| A question the repository cannot answer | it needs his judgement, and guessing produces a plausible wrong answer |
| Whether this engine will ever call host libraries directly instead of translating them | box64's author calls native library wrapping the strength of his project, and Berberis does the same through proxy libraries; it is an architectural choice worth more than any single lowering, with evidence on both sides and nothing in the repository to settle it |
| What the Android milestone is missing | `libnativebridge`'s gating is verified from its source; what ART does after a namespace getter returns null is not, and this bridge forwards a load whose namespace is NULL, so the milestone may be missing isolation rather than capability. Which claim it makes is his |

## 3. When the loop stops

Six conditions stop a line of work. None of them stops the project, and none is
allowed to stop silently: each is recorded before the next item starts.

| condition | what happens instead of stopping |
| --- | --- |
| `main` is red and the revert does not fix it | the failing check, its output and the revert are recorded in #87; the queue continues on items that do not need `main` green |
| A criterion turns out to be unmeetable | the arithmetic that shows it is recorded in #87 with the criterion quoted; the item is parked, not quietly rewritten |
| **The instrument cannot see the work** | the number is reported as blind rather than as unchanged, the tool fix becomes a queue item, and nothing is measured against that number until it is fixed. This was item 1's state on 26 December: the harness reported 1,291 at a tree containing the call work |
| Two documents contradict each other and neither is obviously wrong | both are named, with the line in each, in #87; the item that depends on the contradiction is parked |
| The work needs a decision the charter reserves | it goes on the batch list for his return, with the one-line question and the options |
| A measured number contradicts a published one in a way that changes a plan | the correction is recorded as in section 2, and the plan that rested on the old number is named |

**Where the record lives: the scoreboard issue, #87.** One comment per stop, in a
fixed shape: date, what was being attempted, what happened, what is needed, what
continues meanwhile. A stop recorded anywhere else - a PR comment, a branch name,
a memory file - is a stop that will be lost, because #87 is the page that is read
first.

## 4. What he gets when he returns

One comment in #87, titled "While you were away", with five lines and no more:

1. **What landed.** Each PR with its number and the sha it merged at.
2. **What the numbers did.** Coverage and run share, before and after, each with
   the commit it was measured at and the tool that measured it. A number that was
   not re-measured says so.
3. **What stopped, and why.** One line per stop, pointing at the comment that
   records it.
4. **What needs him.** The batch, in the order of `docs/OWNER.md`, each with the
   time it takes and what it unblocks.
5. **What is running now.** The queue item in flight, and what would show it is
   done.

The shape is fixed so he can read it in one sitting, and so a reader can tell a
quiet week from a stalled one: a report with nothing in line 1 and nothing in line
3 is a week where the loop did not turn.

## 5. What will not happen, even if it looks efficient

- **Weakening a criterion to make a milestone pass.** The criteria are the only
  thing standing between a large release and a vague one.
- **Merging without an approving verdict naming the head.** The consequence is not
  that it was unwise: the merge is reverted, and the PR re-opens with a verdict at
  its head. A merge without one is undone rather than forgiven.
- **Reporting a number nobody measured.** Every number in the scoreboard carries
  the commit and the tool that produced it. A prediction belongs in the PR body,
  where it can be argued with, not in the scoreboard, where it would be read as a
  result.
- **Lowering the high-water mark.** A bar that can be lowered is not a bar, and the
  mark exists to make lowering it impossible without a record.
- **Deleting a branch with unmerged work.** Nothing recovers it afterwards.
- **Publishing a release or a tag.** It is his, and it is the one action that
  cannot be taken back quietly.
- **Editing a published number in place.** The correction is a decision with a
  date, or the history is worth nothing.
- **Treating a ship as an ending.** A release closes a list of milestones, not the
  loop. The next release starts under the same rules, and no criterion from the
  last one is inherited without being re-read, re-dated and, where its tool has
  changed, restated.
- **A branch is not the agents' to delete.** Not a stray one, not a merged one, not
  one an agent created itself, and not by a text-anchored lookup or a control read off
  a page. If a branch should go, the agent names it and the reason, and the owner or
  the director names it back before anything happens. A branch is the only thing in
  this repository whose loss a revert cannot undo, which is why the unrecoverable
  things get a person in front of them. Learned twice on 26 December: once by
  deleting a branch to amend a commit, which closed an open pull request, and once by
  a lookup that matched the wrong row and deleted a live branch instead of a stray one.
- **Changing the test when the test is the one that is right.** When a fix turns a
  pinned test red, the first question is which of the two is right, and the answer
  comes from the manual rather than from whichever is easier to change. On 30
  December a fix took the stack pointer away from every logical-immediate family
  and `the_stack_pointer_is_where_the_logical_immediate_form_writes_it` went red;
  the test was right - `AND (immediate)` does write SP, `ORR`/`EOR` do not - and the
  fix was made to ask each family instead. A test that fails after a fix is a
  question about the fix, not an obstacle to it.
- **Measuring through an instrument that is not the production path.** An
  instrument must run the path a real run takes, or it is measuring itself. On 30
  December the run-share harness built its unit from the manifest's symbol rows
  while a real run builds it from `code_map_for` - every symbol and every FDE start
  whose body decodes to a terminator - and the same cause read **1,323 of 1,369**
  never-entered functions through the instrument and **165 of 211** through the
  production path. A thousand functions were being reported as a lowering gap that
  the loader had already closed. Four instrument failures in one night: a leak test
  that counted its own peer, a clock started before the slow work it was timing, an
  oracle whose image sat at a different address from the engine's, and a unit that
  was not the unit. When the two paths cannot be the same, the difference belongs
  in the output next to the number.
- **Testing an encoding space by specimen when it is small enough to exhaust.** The
  register-31 defect was invisible to two libc functions and to every fixture; the
  exhaustive test over the bitmask immediates found **930 of 1,984** sixty-four-bit
  and **961 of 992** thirty-two-bit encodings wrong - the common `mov xD, #imm`,
  not a corner. Every immediate form in the decoder is a closed space of a few
  thousand encodings, and each one deserves the same treatment, with the expected
  value computed from the encoding fields in the test and never taken from the
  decoder.
- **Trusting a fixture that only ever takes one branch of an instruction.** A
  test that never takes the branch cannot fail on it. The Advanced SIMD milestone's
  vector fixtures wrote `MOVI` in its sixteen-byte form only, so the 64-bit form
  lowered, was never entered, and stored through a register it had already zeroed:
  the first guest instruction the run-share harness met in libc, `copysignf`'s
  `movi v31.2s, #0x80, lsl #24`, killed the host process with SIGSEGV. Every form
  an instruction has, and the whole destination, or the test is a reading. Learned
  on 30 December, on the same day as the two other shapes above.
- **Writing a lowering arm before grepping for the instruction.** Before adding an
  arm, grep the source for the instruction's own form - its mnemonic and its opcode
  word - not for the feature's name. Learned three times in one week, most recently
  on `BLR`: the arms for `BranchRegister` and `BranchLinkRegister` were already
  written and complete, and the feature sat dormant behind one line in
  `is_supported`, so the duplicate was written and then deleted. The same shape cost
  a duplicate live listing and a duplicate `ppoll` forward earlier.
- **Deleting a branch to amend a commit on an open pull request.** Deleting it
  closes the pull request, and GitHub will not reopen it: the button stays disabled
  however many times it is pressed. The amendment is a force-push, or a new commit
  whose message says what changed. Learned the hard way on 26 December: #99 was
  closed by a deleted branch and its replacement is #101, which leaves a stranger
  reading a block verdict with no resolution in the same repository.

## 6. The clock, and what each check looks at

The loop only advances when something wakes it, so the cadence is part of the
plan, and it is three layers rather than one rate.

1. **The agents' own reports drive the loop.** When a writer finishes a step, a
   reviewer signs a verdict, or a check goes red, the report wakes the director
   within seconds. While work is genuinely in flight the loop turns on its own, and
   this layer needs no clock at all.
2. **A recurring check every four hours is the net**, for when nothing is firing: a
   stalled branch, a verdict that never came, a number that moved without a report.
   It reads the four things below and does nothing else.
3. **A tighter check only when something is stalled** - a check that has not run, a
   verdict outstanding past its work - which is the director's judgement, and is
   recorded when it is taken so the next reader knows why the net tightened.

A 30-minute poll would be a substitute for a report rather than a complement to
it, and would burn the very thing the reports exist for. The four-hour check is
deliberately slow: its job is to notice silence, not to do the work.

**What each four-hour check reads, in this order:**

1. **CI on the branch in flight.** The three required checks by name. A red check
   is a stop condition only if the revert does not fix it.
2. **The open PRs and their heads.** `git fetch origin
   refs/heads/<branch>:refs/remotes/origin/<branch>`, then `git rev-parse
   origin/<branch>` for each. The branch ref is fetched explicitly because a clone
   whose refspec maps only `main` - this repository's default - updates nothing on
   a plain `git fetch origin`, and a tracking ref that does not exist or does not
   update fails silently: the reader concludes the push did not land. The
   pull-request list endpoint has served a stale head and a stale body on this
   repository, so it is not the source of truth either.
3. **The queue item's own next action.** Section 1, the row for the item in flight,
   read as an instruction rather than as a description.
4. **The numbers against their sources.** The scoreboard's four figures, each
   checked against the commit, tool and command it names. A figure that cannot be
   re-derived is a figure to report, not one to repeat, and a wrong one is
   corrected the way section 2 says: a decision in the document that carries it
   and a comment in #87, never an edit in place.

**A claim about a set of rows is written by walking the rows.** A sentence that says what a
set of things contains - a page listing the pages it covers, a table of decision rows, a
boundary listing what is in and out - has to be written by walking that set, and any "every"
or "all" in it needs a command beside it that can fail when the set changes. Three instances on
26 December are why this is a rule rather than a habit: a completeness claim in the docs index
whose check could not see the files it claimed about; ledger rows citing line ranges from a
memory of the file rather than from the file; and the release boundary asserting that the M1
refusal gap was still open, at a head written before #137 closed it and merged after.

**And the claim goes stale in the documents you were not editing.** After a merge that changes
code a document describes, the documents that describe it are swept for the same claim in the
same pass, because the statements that go stale are never the ones in front of you. The release
boundary is that instance too: its row 5 and its flag (b) were both true when written and both
false by the time it merged, and neither was in the diff that made them false.

**Sweep by tense, not by file.** The second half is applied by reading for present tense rather
than by opening the files a diff touched, and the distinction is the reviewer's: a row that
carries its commit is a measurement and stays frozen, while a sentence that says "today", "as
it stands", "is still" or "is not met" is a claim about the current tree and is swept whatever
file it lives in. Applied by file the rule rewrites history; applied by tense it keeps the
history and corrects the present. `docs/CRITERIA.md` is the worked example. It is a page about
M1's criterion, and its measurement - 1,156 of 1,195 fixups at `59ac43d` - is frozen and
correct, while the sentence beside it, saying the refusal path does not name the symbol, had
been false since #137 at `d107d53`, a commit that never touched that page. Two statements in
one paragraph, and only one of them was stale. A status row is a claim about the tree too, and
the sweep covers it: `docs/ROADMAP.md`'s M3 row sat beside the M2 row the sweep was editing and
still said "not started" long after the call mechanism merged at `d8fb7d8`, and it was missed by
everyone editing that table until someone read for it.

**A number's anchor is the commit it was run at, always.** A commit is immutable, so a
figure tied to one cannot rot; what rots is a reader's ability to place it. Where that
commit is not an ancestor of the branch the page lives on, the page says so in the same
sentence, and where it is an ancestor but not the tip, it says that too. `docs/CALLS.md`
carries the instance: its `1f7f342` is the right anchor, and the page now says it is the
head of the branch #156 merged and an ancestor of main. The rule also rules out the two
repairs that look cheaper and are both false. Naming the merge commit attaches the number
to a tree it was not measured on, because the instrument moved inside #156 after the run:
`crates/proxy-bridge/examples/real_coverage.rs` gained 60 lines and lost 7 between the
measurement and the merge. Naming "main" is a reference that moves, so the number drifts
from its anchor the next time anything lands.

**A check that finds nothing changed does not report.** The record is the
scoreboard, not a stream of "no change". A check that finds a stop condition
records it and then picks up the next item that does not depend on it.

**If a person takes over,** they run the same four checks in the same order, and
the same rules in sections 2, 3 and 5 apply. Nothing in this page depends on the
worker being an agent, which is the test of whether it is a plan or a wish.

## 7. The daily review

Once every 24 hours the project is read from GitHub rather than from memory. Five
things, each with what it is looked at for and where the finding goes.

| what | what is looked at for | where the finding goes |
| --- | --- | --- |
| **New issues** | a bug report, a question, a request; a symptom that is a wrong answer, a wrong address or a silent bad value takes the `wrong-result` label, because that label is the stable's gate | answered where it was filed; a wrong result also moves the scoreboard's count; a defect that changes what a milestone means goes on his list |
| **New comments on our issues and PRs** | a reviewer's question, a maintainer's objection, a stranger's correction | answered the same day, where it was asked; a correction that changes a published number is recorded as section 2 says - the document that carries it and a #87 comment, with the old number, the new one and the reason - and never applied silently |
| **Discussions** | the outside technical review thread (#53) and anything new | a proposal that names a measured number is checked against `docs/COVERAGE.md`; anything else is answered as advice, labelled as advice |
| **Stars, forks and watchers** | a fork with commits ahead of us is a pull request nobody opened yet | the fork is read; if the work is real it is treated as an external PR, below |
| **A pull request from someone who is not us** | anything: it is the only outside evidence the project gets | **it outranks everything in the queue.** Reviewed the same day, under the same rules - a verdict naming the head - and the queue waits behind it |

The daily review's finding goes in one comment in #87 titled with the date, so the
next reader sees what the day brought without reading GitHub themselves. A day with
nothing in it is written as a day with nothing in it, not left blank: the
difference between a quiet repository and an unread one is what the record is for.

**Everything is recorded there; almost nothing is escalated.** The owner hears about
a day's finding only when it needs him or is worth his eyes: a pull request from
someone who is not us, immediately; an issue or a comment from a real person; a star
or a fork from somebody he would recognise or care about. A daily "nothing happened"
message is not sent. He may be away for a month, and a daily status ping is noise he
would stop reading, which costs the one day it matters.

## 8. The release boundary

A release is a row in the scoreboard, not the end of the loop. Shipping v1.1
changes what the project is pointed at; it does not change how the project is run.

**A release ends when he says ship, and not before.** The milestones in section 1
are the floor of this release, not its contents. More are added inside the same
release, by the rule in section 2, until he says ship - a release whose floor is
met is not thereby finished, because the floor is what he can check from outside,
not what he asked for.

**Nothing resets at the boundary.** The measurement discipline, the verdict-and-
merge rule, the stop conditions and the 24-hour review carry over unchanged. The
scoreboard gains a row rather than turning a page: which release, the tag and its
date, the milestone list it closed with, and the numbers at ship, each with the
commit and the tool that produced it. The rows above stay as they were, so the
next release can be compared with this one.

**The next release's first milestone list is built by the same rule as this one.**
A floor of milestones, each with a criterion fixed before its branch opens, each
checkable by a reader who has only the document and the repository. It is drafted
by the director at the boundary and waits for him with the rest of the batch,
because a release is his to declare and its floor is part of the declaration.

**No criterion carries over unexamined.** At the boundary every criterion from the
previous release is read again and one of three things happens to it: it is
re-affirmed, with its number, the commit it was measured at and the tool that
measured it; it is replaced by a new criterion with its own date; or it is retired
with a note saying why the release no longer needs it. Inheritance by default is
not allowed - a bar met at 50.0% does not become the next release's floor because
it was met once, and a criterion written against a tool that has since changed is
not a criterion until it is restated.

**The instrument is checked at the boundary too.** Before the next release's first
number is published, the harness is run at the tag and the result is compared with
the scoreboard's last row. If they disagree, the boundary is a stop condition of
the third kind in section 3, not a rounding error.

## Limits of this page

- It does not decide what a release contains; `docs/ROADMAP.md` does, and this
  page only says in what order that work happens and what happens at the boundary
  between releases.
- It does not set the criteria; each milestone's own document does, and this page
  repeats them only as the thing to check.
- It assumes the reviewer keeps reading heads while he is away. If the reviewer
  stops, no merge completes and the queue stops behind it: that is a stop condition
  of the first kind, recorded in #87 rather than worked around.
- It does not know whether CI minutes, Codespaces or a Rust toolchain will be
  available on any given day. Each item that needs one says so, so the failure is
  named when it happens rather than after.
