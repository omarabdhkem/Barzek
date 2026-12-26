# Coverage on real compiled AArch64

The committed coverage fixture answers one question: does the decoder handle
every instruction in a file we wrote. It cannot answer the question a reader
actually has, which is how much of real compiled AArch64 this engine handles,
and which missing feature would add the most. This page records that
measurement, what it does not mean, how to reproduce it, and what to build next
in what order.

## What the numbers mean, and what they do not

**"Translates" means every instruction in the function is in the supported
subset and lowers. It does not mean the function runs, and it does not mean it
gives the right result.** Imports, relocations, thread-local storage and the
syscall surface can all still stop a function at run time, and nothing in this
measurement executes the code. The bytes are read straight from the image file
rather than through the runtime loader, which after the M1 work applies every
relocation or refuses the image; so relocation handling, symbol binding and TLS
are outside this measurement entirely.

## Corpus

Five ordinary Linux libraries from one Debian `trixie` arm64 release. The exact
version, size and SHA-256 of each are in [`scripts/corpus.lock`](../scripts/corpus.lock),
in the repository, and the script verifies every download against that file
before extracting it; no binary is committed and the live Debian index is not
consulted for a measurement. `--update-lock` is the only thing that may change
the lock, and it says so in the diff.

**Which version produced the 13.8% below:** `libc6 2.41-12+deb13u5`, the version
the lock pins. The `libc.so.6` row in the table — 237 of 2,683 — is that build
with today's translator.

The earlier single-library page recorded **234** on `2.41-12+deb13u6`. Running
this tool against the tree at that commit reproduces 234 exactly, and today's
translator gives **237 on that same u6 build**, because PR #71 landed thirteen
minutes after the measurement. So the difference between the two pages is the
translator, not the libc version: today's code counts 237 on both builds, and the
number that moved is 234 to 237.

If the mirror stops serving a pinned file, the script fails and names it; it does
not substitute the current version, because that is how a number stops being
reproducible.

| library | package | SHA-256 of the `.deb` | functions measured |
| --- | --- | --- | --- |
| `libc.so.6` | libc6 2.41-12+deb13u5 | `0966fc3da1a26cc57647c68b5736f791b6e7eb498173a7993f63b6c89b4ed4f5` | 2,683 |
| `libz.so.1.3.1` | zlib1g 1:1.3.dfsg+really1.3.1-1+deb13u1 | `0e41b3d7ad8ad7fcd36dd4d61ca91a70018478fc4af652e044f4be770784ddff` | 88 |
| `libsqlite3.so.0.8.6` | libsqlite3-0 3.46.1-7+deb13u2 | `5b09efca71cb7a16d67f5453af3989ae1a84fe6b68c6dd3913de527cb0ca23aa` | 1,408 |
| `libssl.so.3` | libssl3t64 3.5.9-1~deb13u1 | `18edc2b123e8e81efcc14ea5502454b4505285aa9d3325c22315e9304acb25ca` | 604 |
| `libstdc++.so.6.0.33` | libstdc++6 14.2.0-19 | `6669b0c52a2e7c6af9adfdabce3ff6e286065cdfbc7b85280862b5f799daebee` | 4,542 |

The libraries are shipped stripped, so the functions measured are the exported
ones: `readelf -sW` on a stripped object shows the dynamic symbol table, which is
what a consumer of the library can actually call. `zlib` is small enough to be
the check that the ranking is not an artifact of one large C library; it imports
four libc functions and almost nothing else.

## How to reproduce

```text
python3 scripts/blocker-report.py
```

That one command reads `scripts/corpus.lock`, verifies and extracts the packages, writes a
manifest per library, runs
`cargo run --release -p proxy-bridge --example real_coverage` over all five, and
writes `blocker-report.json` next to the printed table. For one library, add
`--library libsqlite3-0`. To reproduce the earlier single-library measurement
from an image already on disk:

```text
python3 scripts/blocker-report.py --image libc.so.6 --names functions.txt --label libc.so.6
```

## Result, measured 2026-12-26 at `5474966`

| library | functions lowered | of | share |
| --- | --- | --- | --- |
| `libc.so.6` | 237 | 2,683 | 8.8% |
| `libz.so.1.3.1` | 11 | 88 | 12.5% |
| `libsqlite3.so.0.8.6` | 194 | 1,408 | 13.8% |
| `libssl.so.3` | 131 | 604 | 21.7% |
| `libstdc++.so.6.0.33` | 718 | 4,542 | 15.8% |
| **total** | **1,291** | **9,325** | **13.8%** |

Across the corpus: 9,427 of 514,929 instructions sit inside a lowered function
(1.8%). On `libc.so.6` alone, 29,810 of 32,240 distinct words lower, and weighted
by how often each word occurs, 133,796 of 141,048 occurrences (94.9%).

## What to build next, ranked by functions unlocked

Every function's full set of causes is collected, by decoding every word rather
than stopping at the first one. *Sole* means the cause is the only thing blocking
that function, so fixing it lowers the function immediately. *Affected* means the
cause appears somewhere in the function's set and may sit behind other blockers.

| sole | affected | cause |
| --- | --- | --- |
| 2,193 | 4,894 | direct call (`BL`) to another function |
| 1,206 | 2,328 | direct branch (`B`/`B.cond`/`CBZ`/`TBZ`) outside the function |
| 389 | 730 | decoder refuses: data processing immediate / bitfield |
| 291 | 828 | indirect branch or call (`BR`/`BLR`) |
| 230 | 567 | decoder refuses: data processing register / conditional select or compare |
| 184 | 286 | decoder refuses: loads and stores / pair |
| 167 | 190 | system call (`SVC`) |
| 101 | 322 | decoder refuses: SIMD and floating point / data processing |
| 94 | 211 | decoder refuses: loads and stores / register, unsigned immediate |
| 82 | 391 | decoder refuses: loads and stores / register, unscaled, pre/post-indexed or unprivileged |

Greedy order, each step assuming the previous ones are fixed:

| step | fix | adds | running share |
| --- | --- | --- | --- |
| 1 | direct call (`BL`) to another function | +2,193 | 3,484 of 9,325 (37.4%) |
| 2 | direct branch outside the function | +2,072 | 5,556 of 9,325 (59.6%) |
| 3 | indirect branch or call (`BR`/`BLR`) | +698 | 6,254 of 9,325 (67.1%) |
| 4 | data processing immediate / bitfield | +576 | 6,830 of 9,325 (73.2%) |
| 5 | data processing register / conditional select or compare | +496 | 7,326 of 9,325 (78.6%) |
| 6 | SIMD and floating point / data processing | +311 | 7,637 of 9,325 (81.9%) |
| 7 | loads and stores / register, unscaled, pre/post-indexed | +306 | 7,943 of 9,325 (85.2%) |
| 8 | loads and stores / pair | +270 | 8,213 of 9,325 (88.1%) |
| 9 | loads and stores / register, unsigned immediate | +191 | 8,404 of 9,325 (90.1%) |
| 10 | system call (`SVC`) | +185 | 8,589 of 9,325 (92.1%) |

## What this says about the plan

The winner is not a new finding: the two largest causes are both the one-function
call contract, which is M3 in the roadmap. Fixing `BL` and out-of-function
branches takes the corpus from 13.8% to 59.6% of functions, and that is the whole
of the first two steps. A report that only rediscovered M3 would have told us
nothing; what it adds is the size of the step, the fact that indirect calls
(`BR`/`BLR`, +698) come immediately after rather than somewhere later, and that
bitfield instructions (`SBFM`/`UBFM`, the sign and zero extensions) are the
largest single decoder gap at +576.

The corpus also corrects the shape of the earlier single-library picture: on
`libc.so.6` alone, system calls look like the third-largest cause; across five
libraries they are tenth, because `libstdc++` and `libssl` call far more than
they trap.

## Where the two views disagree

The translator and the word scan agree on every function in the corpus: zero
functions where one says a function lowers and the other finds a blocker, and
zero where the translator refuses a function and no single word explains it. The
scan only follows instructions the translator would reach, so a refusal in dead
code does not count as a blocker; if that walk ever drifts from the translator's
own, the disagreement list is where it shows up instead of being resolved by
hand.

## Previous measurement, 2026-12-25

The earlier single-library page recorded 234 of 2,683 functions on
`libc6_2.41-12+deb13u6`, 1,850 instructions inside them, and 29,735 of 32,240
distinct words. Running this tool against the tree at that commit (`fdf5dd0`)
reproduces those numbers exactly: 234, 1,850 and 29,735 of 32,240. The current
code gives 237 because PR #71, which landed thirteen minutes after that
measurement, lowered the add form of a compare; the three functions are that
change. The weighted-occurrence line differs by 0.2% (132,874 against 133,149 at
the same commit), which is small enough to be a difference in how overlapping
symbols are counted and is recorded here rather than smoothed over.
