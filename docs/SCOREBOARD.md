# The scoreboard

**This file owns the current value of every number the project quotes, and the commit it
is current at.** One number, one place: the value, the commit it was measured at, and the
tool or command that produced it. The named documents - `docs/COVERAGE.md`,
`docs/BENCHMARKS.md`, `docs/RELOCATIONS.md` - are the records this file quotes; a reader
who wants the full measurement, the corpus table or the raw run goes there, and a reader
who wants to know what the number is today comes here. Other documents reference a number
by name and point here; where one must print a value to be readable, it carries the
commit and the tool beside it, so a reader can tell at a glance whether it is current.
Where a record document names a different commit for the same measurement, this file says
which of the two is the row of record, so that two commits with one value cannot read as
two values.

**Why it lives in the repository rather than in issue #87.** The scoreboard was an issue
body until 26 December 2026. That day an edit to it was accepted by the web editor and
the original text was posted instead, so the body went stale with a comment saying so. An
issue body cannot be diffed, reviewed or reverted, and the record the project is judged
by should be none of those things. #87 stays as it is, stale table and correcting comment
included, as the record of what happened.

**How a number changes.** A number changes here, in the row that owns it, and every
document that quotes it is updated in the same pull request or references this file
instead. That is a merge rule, not a convention: it is the fifth rule in
[`CONTRIBUTING.md`](../CONTRIBUTING.md)'s merge rules, and it is enforced the same way
as the verdict rule. Nothing here is edited in place: a new measurement is a new row,
and the old row stays with its commit.

## 1. Correctness: open wrong-result bugs

| value | as of | source |
| --- | --- | --- |
| **1 open, and it is not a wrong-result bug** | 2026-12-26 | the open issue list: `is:issue is:open` returns 1, #87, the scoreboard issue itself, which stays open by design; 6 closed |

The `wrong-result` label is the stable's gate: a symptom that is a wrong answer, a wrong
address or a silent bad value takes it when filed, and this count is the number of open
issues carrying it. Until the label exists, the count is **open issues that are not the
scoreboard issue**. `is:issue is:open` returns one issue, #87, which is the scoreboard
issue itself and stays open by design, so the count of open issues that are not it is
zero: zero wrong-result bugs, against one open issue that is not a bug. A bug closed
without a test that failed first is not counted as fixed.

## 2. Coverage: functions that translate, per library in the pinned corpus

| library | package (Debian trixie, arm64) | `.deb` SHA-256 | lowered | of | share |
| --- | --- | --- | --- | --- | --- |
| `libc.so.6` | `libc6 2.41-12+deb13u5` | `0966fc3da1a26cc57647c68b5736f791b6e7eb498173a7993f63b6c89b4ed4f5` | 238 | 2,683 | 8.9% |
| `libz.so.1.3.1` | `zlib1g 1:1.3.dfsg+really1.3.1-1+deb13u1` | `0e41b3d7ad8ad7fcd36dd4d61ca91a70018478fc4af652e044f4be770784ddff` | 11 | 88 | 12.5% |
| `libsqlite3.so.0.8.6` | `libsqlite3-0 3.46.1-7+deb13u2` | `5b09efca71cb7a16d67f5453af3989ae1a84fe6b68c6dd3913de527cb0ca23aa` | 194 | 1,408 | 13.8% |
| `libssl.so.3` | `libssl3t64 3.5.9-1~deb13u1` | `18edc2b123e8e81efcc14ea5502454b4505285aa9d3325c22315e9304acb25ca` | 131 | 604 | 21.7% |
| `libstdc++.so.6.0.33` | `libstdc++6 14.2.0-19` | `6669b0c52a2e7c6af9adfdabce3ff6e286065cdfbc7b85280862b5f799daebee` | 718 | 4,542 | 15.8% |
| **total** | | | **1,292** | **9,325** | **13.9%** |

**Provenance:** measured at `247ec72` on 2026-12-26 with the instrument that offers each
function to the translator twice, once as its own body and once inside a unit with its
direct callees, and re-runnable at `1fb4d3a` where that instrument is in the tree;
`python3 scripts/blocker-report.py` against the corpus pinned in `scripts/corpus.lock`.
`docs/COVERAGE.md` is the record; this table quotes it.

**The figure this replaces is 1,291 of 9,325, 13.8%**, the pre-instrument harness. Section
2a records it as superseded; it is not the current number and it is not what a reader
should carry away from this table.

**Where the figure is recorded, and where it can be re-run.** `docs/COVERAGE.md` records
it at `247ec72`, measured with #100's harness brought into that tree, and that is the row
of record: it carries the run's unit statement and the paired previous-tool figure beside
the number, which is what a reader needs to check it rather than take it. The reproduce
command below names `1fb4d3a` instead, where the harness is already in the tree and a
worktree needs no file substitution. Both are legitimate measurements and they agree
field by field, so this is not a disagreement about the value: it is one figure with a
record commit and a rerun commit, and a reader who wants to check the number rather than
the label can use either. `scripts/corpus.lock` is unchanged by this and keeps `247ec72`
in its header, because it pins the same five libraries at both commits.

**"Translates" means every instruction in the function lowers.** It does not mean the
function runs and it does not mean it gives the right result: imports, relocations,
thread-local storage and the syscall surface can still stop it, and nothing here executes
the code.

### 2a. The instrument changed, and that is its own row

| measurement | commit | tool | value |
| --- | --- | --- | --- |
| pre-instrument baseline | `5474966` | the harness before 26 December 2026 | 1,291 of 9,325, 13.8% |
| the same tree, new instrument | `d8fb7d8` | the harness that translates a unit containing the callee and states the unit it built | **1,292 of 9,325, 13.9%** |

The instrument change bought one function and the cause table below, which is the more
valuable of the two. No number is compared across the change until both baselines are
recorded at the same commit; `5474966` cannot run the new harness, because
`TranslationUnit` and `translate_unit` landed in `d8fb7d8`, which is not an ancestor of
that tree - so the old baseline stays as the old tool's number and says so.

The same run also recorded 9,444 of 514,929 instructions inside a lowered function
(1.8%), 93,852 of 100,788 distinct words, 493,984 of 514,929 weighted by occurrence
(95.9%), and two functions in a disagreement list, `cnd_init` and `wcscspn`, which are a
translator defect rather than an instrument one.

**The unit, quoted from the run's own JSON:** "each function is offered to the translator
twice: as a body of its own, and as a unit with the function at every direct `bl` target
that is a function in the same library, one level deep. A function counts as lowered when
either offer is accepted."

**Reproduce it:** a worktree at `1fb4d3a`, no file substitution because #100 is merged
there, then `python3 scripts/blocker-report.py --json-out /tmp/report-1fb.json` with the
same pinned corpus and lock.

**Why the reproduce command names `1fb4d3a`.** It is the commit where the harness is
already in the tree, so one command in a plain worktree reproduces the row with no file
substitution. The same numbers come out at `247ec72` with #100's harness brought in, and
the two runs were compared field by field against their JSON rather than against the
printed tables. `d8fb7d8` produces the same pair again; it is not quoted here because it
is neither the record nor the rerun point, and naming three commits for one figure asks
the reader to work out which is current.

**Why the pair differs by exactly one function.** At the same tree the old tool gives
1,291 with `libc.so.6` at 237 and the other four libraries identical - so the new
instrument's one function is in `libc.so.6`.

### 2b. The cause table

*Sole* means the cause is the only thing blocking that function; *affected* means it
appears anywhere in the function's cause set.

| cause | sole, pre-instrument | sole, new instrument | affected, pre-instrument | affected, new instrument |
| --- | --- | --- | --- | --- |
| direct call (`BL`) to another function | 2,193 | **1,829** | 4,894 | **5,022** |
| branch outside the function | 1,206 | **1,216** | 2,328 | **2,537** |
| decoder: data processing immediate / bitfield | 389 | **345** | 730 | **952** |
| indirect branch or call (`BR`/`BLR`) | 291 | **281** | 828 | **992** |
| system call (`SVC`) | 167 | **168** | 190 | **495** |
| decoder: loads and stores / pair | 184 | **129** | 286 | **335** |

Every cell above comes from `docs/COVERAGE.md`'s table at the commit named in 2a, which is
the record for this measurement. A cell that ever cannot be filled from the record says
"not recorded" rather than borrowing the old value or the new total.

### 2c. The floors

| milestone | floor | of | share | note |
| --- | --- | --- | --- | --- |
| M3 inter-function calls | **4,663** | 9,325 | 50.0% | fixed before the work; `docs/CALLS.md` |
| M3b bitfield family | **345** | 9,325 | 3.7% | restated from 389 on 2026-12-26 by recorded decision, because the instrument changed |
| sum of the two | **5,008** | 9,325 | 53.7% | arithmetic over two published criteria, 4,663 + 345 |

The reachable set is a different claim with its own method: the greedy accumulation in
`docs/COVERAGE.md` prints 5,814 of 9,325, 62.3%, after step 3, and 6,390, 68.5%, after
step 4. Those are the accumulation's running totals, not an independent measurement.

## 3. Speed: the translator against native code

| value | what it is | host | commit | source |
| --- | --- | --- | --- | --- |
| **13.29x** native C, translator | one synthetic workload: summing a 1,024-element `u64` array | GitHub Actions `ubuntu-latest` | `876bafd` (v1.0.0) | `docs/BENCHMARKS.md`, workflow run `51747519524` |
| **24.47x** native C, interpreter | the same workload and run | the same | `876bafd` | `docs/BENCHMARKS.md` |
| **1.84x** translator over interpreter | 6.100598 µs interpreter against 3.314313 µs translator, same run and host | the same | `876bafd` | `docs/BENCHMARKS.md`'s derived rows |

**The ratio is within-host only.** Rows from different hosts are never compared or
averaged: the native reference alone moved 1.50x between two hosts.

**Three limits, recorded beside the numbers rather than in a footnote.**

1. **13.29 is not a speedup.** `docs/BENCHMARKS.md` warns that the third column's lower
   ratios are a host effect, and the translator row includes the per-call guest memory
   allocation in its timing.
2. **13.29 is not a translation number.** `create_translated_trampoline` calls
   `translated_guest_memory`, which builds a fresh 64 KiB `GuestMemory`
   (`DEFAULT_STACK_SIZE`) and frees it on every call, while the block runs on
   caller-owned memory; the interpreter pays none of it. The test
   `translated_trampoline_allocates_fresh_guest_memory_per_call` says so. Removing that
   allocation from the timed path is a queue row, and every speed number is downstream
   of it.
3. **1.84 is a lower bound** on the translator's advantage, for the same reason.

**What other engines publish is not on this scale.** mc2llvm reports 47% of natively
compiled x86-64 on statically translated EEMBC and 24.5% on dynamically translated SPEC
CINT2006 on an Intel i7-6700 - and the 24.5% appears in its abstract only, with no
CINT2006 table in the body. Digitalis's ten rows with a native baseline run from 15.6%
to 74.2% of native, median 28.7%, and the spread is the information: the same translator
in the same run is 74% on `bcrypt` and 16% on `pcre2`.

## 4. Milestones

| milestone | status | evidence |
| --- | --- | --- |
| M1 relocations | **landed**, `d70652b` | 1,156 of `libc.so.6`'s 1,195 fixups apply; 39 refused by type and offset: 14 `TLS_TPREL64`, 2 `IRELATIVE`, 23 against the 22 symbols imported from `ld.so` |
| M2 symbol binding | **landed**, `41db9b1` | an import binds to the defining object's copy, `DT_NEEDED` dependencies are loaded by soname from one directory, and an import nothing defines is refused with the symbol and the offset, and the soname when the version-need table names one; `libc.so.6`'s 22 imports classified and reported |
| M3 inter-function calls | **part landed**, `d8fb7d8` | the call mechanism merged; by its own done-when the milestone is not met - the instrument now sees it (1,292), and the branch and indirect remainders are unbuilt |
| M3b bitfield family | specified, #94 | `docs/BITFIELD.md`; floor 345, restated from 389 |
| M4 syscall surface | not started | |
| M5 TLS, the models the corpus uses | not started | initial-exec and `TLSDESC`; both, or `libstdc++` cannot load |
| M5b ifunc resolvers | not started | owner's decision, 26 December 2026 |
| M6 register allocation | not started | behind the timed-path row and the first-gear work |
| M7 the library runs unmodified | not started | depends on M3 |

**2 of 7 v1.1 milestones pass their criterion as written.** M1's code half is met at
`d70652b` and its counts now carry the `sha256` of the object `scripts/corpus.lock` pins;
M2's is met at `41db9b1`. The rest are not. The count is over the seven
that carry a pass criterion in `docs/ROADMAP.md`; M3b and M5b were added later and carry
their own.

## 5. Relocations: the loader's number

| value | what it is | commit | source |
| --- | --- | --- | --- |
| **1,156 of 1,195** | `libc.so.6` fixups the implemented types cover, counted by classifying the object's tables outside the loader; no load of this object applies them, because it carries fixups M1 refuses | `d70652b` | `docs/RELOCATIONS.md`; 1,094 `RELR` plus 101 explicit relocations |
| **39 refused** | 14 `TLS_TPREL64`, 2 `IRELATIVE`, 23 against the 22 symbols imported from `ld.so` | `d70652b` | `docs/RELOCATIONS.md` |

The applied count was published as 1,179 with the same 23 listed as refused, which summed
to 1,218; it was corrected to 1,156 applied and 39 refused in #98, and that correction is
the first instance of the rule this file exists to enforce.

## How this file is checked

Every row can be reproduced from the commit and the command it names. A row that cannot be
reproduced is a row to report, not one to repeat; a wrong row is corrected by a decision
naming the old value, the new one and the reason - in this file, with the old row kept -
and a comment in #87, never by an edit in place.
