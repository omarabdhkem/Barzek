# Coverage on real compiled AArch64

**Coverage is what this page leads with, and it is four figures, not one.** They answer
four different questions, they are never interchangeable and they are never added
together. The newest is the production path on one library, and it is the one that
decides what the engine can do today:

| figure | what it counts | population | measured |
| --- | --- | --- | --- |
| **96.7%** | functions **lowered** | 2,594 of **2,683** in `libc.so.6`, through `code_map_for` with the loader's own map | 31 December 2026 at `025869c` |
| **31.0%** | functions **entered and returned**, of those that lowered | 805 of **2,594**, input set `38fd6a82b9444b3f` | 31 December 2026 at `025869c` |
| **20.8%** | functions **lowered** | 1,942 of **9,325** across the five pinned libraries | 29 December 2026 at `9953b4f` |
| **9.18%** | functions **lowered** end to end | 21,142 of **230,306** across a twenty-library block of Debian trixie | 26 December 2026 at `4582b14` |

**Each of the four has a row of record elsewhere, and this table defers to it.** The two
31 December figures are [`BETA-READINESS.md`](BETA-READINESS.md)'s, measured through the
production path with the harness's input set pinned; the 20.8% is the value
[`SCOREBOARD.md`](SCOREBOARD.md) section 2 owns, and it is the figure this page's
five-library corpus section carries; the 9.18% is the twenty-library block measured
below. None of them is restated here as a new measurement.

**Correctness is second here, and it keeps its population and its input set.** Of the
2,594 functions that lower on `libc.so.6`, 805 enter and return on the arguments the
harness gives them, and 1,789 do not execute: 485 read below the first page, 461 reach
a callee the translator refused, 449 raise an exception the engine surfaces rather
than issues, and the rest are memory accesses at addresses the guest was given no
region for. Those classes are listed rather than summed because most of them are the
harness's boundaries made visible as much as the engine's limits - and **a coverage or
correctness figure without its population, its input set and its commit is not a
fact.** Each row above carries all three.

**No figure on this page is an estimate.** Every one of them came from running `scripts/blocker-report.py` or
`crates/proxy-bridge/examples/run_share.rs` over the corpus pinned in
`scripts/corpus.lock`, which needs a Rust toolchain and the pinned packages. So this
page cannot produce a fresh figure on demand, and it does not pretend to: **the newest
run it carries is dated 31 December 2026**, and a later one arrives as a new section
with its own commit, date and input-set hash. Nothing here is edited in place to carry
a new number.

## The run share, measured 2027-01-01 over the pinned corpus

**The question this answers is not one of the four above, which is why it is a section and not a fifth row.** Of the 9,325 functions the corpus offers, how many did the harness get far enough to run and compare against `qemu-aarch64` and find the same? Not how many lowered (the 20.8% row), not how many entered and returned on the production path (the 31.0% row), and not whether the functions that ran are correct in general: this is a share of functions one fixed input set reached, and a lower bound on correctness.

**The figure, at run 53148064326:** 1,622 of 9,325 = **17.4%**. Of the 1,653 functions that reached a verdict, 1,622 matched, 20 differed, and 11 were functions the reference faulted on after the engine had returned a value. Count those eleven as the disagreements they are and the disagreement rate is **1.9%**, rather than the 1.2% that dropping them gives.

**What does not move.** Nine runs at this input set - 53142757531, 53144290549, 53146687440, 53148064326, 53150581386, 53154290358, 53156238530, 53158316716, 53159273509 - all print 20 disagreements and 1,633 functions matched-plus-not-compared, so all nine had 1,653 functions reach a verdict. Only the boundary between agreement and death moves, by at most seven functions, and that is 0.08 percentage points: the resolution of the instrument. A change that moves the share by less than that is inside the noise and is not progress.

**Instrument and commit.** `scripts/run-share-corpus.py` driving `crates/proxy-bridge/examples/run_share.rs`, comparing through `scripts/run-share-oracle.py` against the pinned `qemu-aarch64`. The script is on main since `#417` (merge commit `fcbd8b7`), which is also the change that counts the faulted functions as disagreements rather than dropping them. The runs are named by their id because a pull request's merge ref disappears when the pull request merges.

What follows is the rest of that: the run share the corpus job publishes, what the numbers mean, the unit each one measures,
the corpus and its limits, how to reproduce a run, and then every measurement this page
has carried, newest first, each at the commit it was taken.

## What the numbers mean, and what they do not

**"Translates" means every instruction in the unit is in the supported subset
and translates. It does not mean the function runs, and it does not mean it
gives the right result.** Imports, relocations, thread-local storage and the
syscall surface can all still stop a function at run time, and nothing in this
measurement executes the code. The bytes are read straight from the image file
rather than through the runtime loader, which after the M1 work applies every
relocation or refuses the image; so relocation handling, symbol binding and TLS
are outside this measurement entirely.

## The unit this page measures

A number whose unit is unstated means nothing, so the tool prints its unit with
every run, `blocker-report.json` carries it, and it is repeated here:

> each function is offered to the translator twice: as a body of its own, and as
> a unit with the function at every direct `bl` target that is a function in the
> same library, one level deep. A function counts as lowered when either offer is
> accepted. A refusal is explained from the function's own code and from the
> callees' code the unit included.

Three things follow from that, and each one is part of the measurement rather
than a detail of the tool.

- **A call into a body the unit contains is not a cause.** The translator is
  asked about the call with the callee present, which is what the engine needs to
  accept it.
- **A call whose target has no body in the measured image is still a cause, and
  the table names it that way.** The corpus's 35,019 direct calls have three
  target kinds, and only the third has a body the harness can hand the translator:

  | target of the call | calls | share | distinct addresses |
  | --- | --- | --- | --- |
  | PLT stub, which ends in `br x17` | 24,890 | 71.1% | 2,217 |
  | code in `.text` the stripped symbol table does not name | 6,349 | 18.1% | 1,118 |
  | exported function whose body the unit can include | 3,780 | 10.8% | 560 |

  The count is once per measured name — the 9,325 exported names — so a call in a
  range two names share is counted twice: the same census over distinct call-site
  addresses gives 31,990, and the 3,029 difference is symbol aliasing, not missing
  calls.

  No body is invented for the first two: a guessed extent would make the number a
  property of the guess.

  **The first version of this census had four rows, and the fourth was a mistake
  worth recording.** It split the unnamed code into 4,990 calls to addresses
  inside the window from the lowest exported function start to the highest
  exported function end, and 1,359 calls to addresses outside that window. The
  window is a property of the symbol table's range, not of the engine: both sides
  are the same case, code in `.text` that no symbol names. The 1,359 are 73
  distinct addresses, every one 4-byte aligned, in `.text`, all of them past the
  last exported function in libc and libstdc++ or around the ends of libsqlite3
  and libssl, and the bytes at the first of them in libc read as the
  single-threaded fast path of an atomic compare-and-swap: a flag load, a branch,
  an `ldxr`/`stxr` loop and `ret`, 48 bytes each, one every 0x30. A reviewer asked
  what the fourth row was, and the honest answer is that it was a window drawn
  around a range and then argued from as though it said something about the
  engine. Three engine cases, four census rows, and the row that carried no
  engine meaning was the one drawn around a window.
- **Including a callee makes the caller pay for the callee's instructions.** A
  function whose only apparent problem was a call lowers only when the callee
  lowers too. This is the engine's rule, not the tool's: `translate_unit` decodes
  every instruction of every body in the unit and refuses the unit on any
  instruction outside the supported subset.

## Corpus

Five ordinary Linux libraries from one Debian `trixie` arm64 release. The exact
version, size and SHA-256 of each are in [`scripts/corpus.lock`](../scripts/corpus.lock),
in the repository, and the script verifies every download against that file
before extracting it; no binary is committed and the live Debian index is not
consulted for a measurement. `--update-lock` is the only thing that may change
the lock, and it says so in the diff.

**Which version produced the numbers below:** `libc6 2.41-12+deb13u5`, the
version the lock pins. The `libc.so.6` row — 238 of 2,683 — is that build with
today's translator.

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

## Limitations of the corpus

**The sample is not random, and it favours large libraries.** The second corpus
(`scripts/corpus-2.lock`) is selected by size: the largest shared libraries in
each distribution's own arm64 index, ranked by file size, one per upstream family. Size
ordering is deliberate, because a large library carries more functions and more
blockers than a small one and the census needs enough functions to attribute a
cause to. It also means the share computed over that list describes that list: a
large library is not a typical library, and a figure from this corpus is not an
estimate of the share over all ARM64 code.

**The corpus is narrowed by component as well as by size.** Candidates are the
packages classified `Section: libs` in each distribution's own index, so a library
that ships in a package classified some other way is not in the pool. Debian's
pool is `main` only: `contrib`, `non-free` and `non-free-firmware` are excluded,
and `main` is Debian's whole free archive. Ubuntu's pool is `main` + `universe`,
because Ubuntu's `main` is the supported subset rather than the whole free
archive, and `restricted` and `multiverse` are excluded. Each exclusion is named
with its reason in `scripts/corpus-exceptions.md`, and the exact index URLs read
for each distribution are in the lock header. A reader comparing a figure from
this corpus with one from a different pool is comparing two different populations.

**The top 20 is chosen per distribution and never pooled.** Each distribution's
list is its own ranking of its own index, and a table for one distribution is not
combined with the other into a single number. Where the same soname appears in
both lists, that pair is declared in the lock before any run and is reported as a
pair.

**The trixie list is not twenty different projects, and the lock says which ones
it repeats.** Six of its twenty slots are AMD's ROCm stack - `rocsolver`,
`rocsparse`, `rocblas`, `rccl`, `rocrand` and `amd-comgr` - and two more are Rust
(`rustc` and `rustc-web`). That is eight of twenty slots on two vendors' stacks,
against noble's twenty distinct families. The rule cannot see it: ROCm ships each
library as its own source package with its own name, and `rustc` and `rustc-web`
are genuinely different source packages, so a rule that clusters by source package
name - the only mechanical rule available - keeps them apart. The consequence is
stated rather than fixed: a figure from the trixie list is weighted toward LLVM,
ROCm and browser engines, and a cause that is common in those is common in the
table for that reason as well as for its own.

**The selection is closed before any measurement.** `scripts/select-corpus.py` is
the rule, `scripts/corpus-2.lock` is the result, and
`scripts/corpus-exceptions.md` records every deviation with its reason. Nothing is
added, substituted or dropped after the list is fixed; a library measured later is
its own section and is measured alone.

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

**The old sequence's base comes from a later commit than the counts it is built
on.** `docs/BITFIELD.md` cites counts measured at `5474966`, whose tree has neither
the greedy code nor the driver: `fn greedy` enters
`crates/proxy-bridge/examples/real_coverage.rs` at `9ef8c7c` and
`scripts/blocker-report.py` enters the repository at `1291ffb`, both after
`5474966`. The table carrying those counts was published in `docs/COVERAGE.md` at
`0a46ada`, a documentation commit. So the sequence stands on a base produced after
the commit the counts come from, and it cannot be reproduced from `5474966` alone.

**Everything from here down is the record, newest first, and it is not edited in
place.** A section states the measurement at the commit and date in its heading and
stays as written when a later run supersedes it; a superseded figure is still the truth
about the tree it names. The summary table at the top of this page is the one place that
says which of them is current, and it names the commit for each.

## The refusal census over the pinned busybox, measured 2027-01-01 at `0aec1cd`

The five-library corpus pinned in `scripts/corpus.lock` measures what the engine
lowers. This is the other question a real program asks: how many of the words in a
shipped binary the translator refuses. The binary is busybox for AArch64, sha256
`61781806ad3650b0b9d2b3fc6971e2bffdca967af1a95375abd0578bafff14fb`, and the
count comes from calling the tool over it rather than from a table:

```
cargo run -p translation-core --release --example refused_words -- busybox-arm64
```

| measurement | figure |
| --- | --- |
| `REFUSED 425 of 356715` (the tool's own line) | 425 of 356,715 executable words (0.12%); class 243 (scalar double precision) 0 of 160, class 1267 (the `sf` 1 rows of the same conversion group) 0 of 113, class 241 (scalar single precision) 0 of 50, class 484 and class 486 (the writeback vector load and store) 0 |

The count has moved through the day as the class was lowered: 600 refused and
130 in class 243 at the start, 567 and 97 after the scalar double arithmetic,
533 and 63 after the comparison, 522 and 52 after `fcsel` and the two `fabs`
words, and 505 and 35 after the `fmov` immediate row. The four scalar
conversions (`scvtf`, `ucvtf`, `fcvtzs`, `fcvtzu` at both integer widths) then
took the double-precision family from 35 refused to **none**. The 46 words that
moved are two classes and the table has to be read by class number, not by size:
class 243 lost 35 of 160 and class 1267 lost 11 of 113, and those two are the
`sf` 0 and `sf` 1 halves of the same conversion group.

Class 241, the single-precision half of the same families, then went from 23 of
its 50 words refused to **none**, in two slices and 23 words. The first took the
four scalar families at `type` 00 - `fcsel` 7, `fmul` 5, `fmov` immediate 3,
`fadd` 2, `fdiv` 2, `fneg` 1 and `fsub` 1, 21 words - and the count went from 459
to 438. The second took `fcvt` between the two formats, 2 words, and the count
went to 436. Those 2 are why the class reads 23 here and 22 in the
function-body census: one of the two `fcvt` words sits in an executable section
outside any function body, so a count scoped to bodies does not see it.

The writeback rows of the 128-bit vector load and store then took the count from
436 to 425, and this one is worth reading by class rather than by total: **11
words moved, in two classes, and three of the four classes the row spans never
appear in the table at all.** The class is bits 31..21, and both `opc` (bits
23..22) and the top two bits of `imm9` (bits 21..20) sit inside it, so one
encoding row - the store with a writeback, say - lands in up to four classes
depending on the sign and size of the offset. Class 484 held the nine store
words, class 486 the two post-index loads, and a class one word deep ranks below
the printed window, so a table that shows the top classes can undercount a row
without anything in it being wrong. That is the same lesson as the 31 Dec misread
of 243 for 241, one level down.

The body census in the Maabar repository sees 10 of those 11: `0x532568`,
`ldr q0, [x19], #0x10`, lies outside any function body, which is the same
difference the `fcvt` word showed above.

The split is by encoding row and not by width, which is what the counts say.
`fcvt` is not `fadd` with `type` 00: `type` names its source precision and the
opcode names its destination, it has one operand, and its two valid
combinations are one direction each - opcode 4 with `type` 01 narrows, opcode 5
with `type` 00 widens - while the other two are unallocated. The four families
share their layouts with the double rows and differ only in `type`, which is the
difference a lowering can ignore and still run.

The before and after tables were diffed row by row, not read off the top of the
list. That matters: a class that sits below the printed window in one table and
inside it in the other looks like a class that moved when nothing about it
changed. The first version of this paragraph read `241` as `243` because two
rows carried the same-looking number, and claimed a class had moved that had
not.

## The five-library corpus, measured 2026-12-29 at `9953b4f`

**This is the newest run of the five-library corpus, and it is what that measurement
means today.** The 26 December runs below are the record at the commits they name and
stay as written.

**1,942 of 9,325 functions lower, 20.8%**, same unit as stated above, same five manifests
from `scripts/corpus.lock`:

| library | package (Debian trixie, arm64) | `.deb` SHA-256 | lowered | of | share |
| --- | --- | --- | --- | --- | --- |
| `libc.so.6` | `libc6 2.41-12+deb13u5` | `0966fc3da1a26cc57647c68b5736f791b6e7eb498173a7993f63b6c89b4ed4f5` | 654 | 2,683 | 24.4% |
| `libz.so.1.3.1` | `zlib1g 1:1.3.dfsg+really1.3.1-1+deb13u1` | `0e41b3d7ad8ad7fcd36dd4d61ca91a70018478fc4af652e044f4be770784ddff` | 25 | 88 | 28.4% |
| `libsqlite3.so.0.8.6` | `libsqlite3-0 3.46.1-7+deb13u2` | `5b09efca71cb7a16d67f5453af3989ae1a84fe6b68c6dd3913de527cb0ca23aa` | 291 | 1,408 | 20.7% |
| `libssl.so.3` | `libssl3t64 3.5.9-1~deb13u1` | `18edc2b123e8e81efcc14ea5502454b4505285aa9d3325c22315e9304acb25ca` | 144 | 604 | 23.8% |
| `libstdc++.so.6.0.33` | `libstdc++6 14.2.0-19` | `6669b0c52a2e7c6af9adfdabce3ff6e286065cdfbc7b85280862b5f799daebee` | 828 | 4,542 | 18.2% |
| **total** | | | **1,942** | **9,325** | **20.8%** |

Across the corpus: 23,829 of 514,929 instructions sit inside a lowered function (4.6%),
against 9,444 (1.8%) at `247ec72`.

**Reproduce it:** `python3 scripts/blocker-report.py --json-out /tmp/report.json` in a
worktree at `9953b4f`, against the corpus pinned in `scripts/corpus.lock`. The `.deb`
digests in the table are that run's own `deb_sha256` field, so the number and the file it
came from travel together.

### FMOV, measured in words

The FMOV work landed in three changes - the four operand classes with the class-count
split (#290, #291) and the two element-to-GPR rows (#292) - and the number that belongs
with it is a word count inside one section of one pinned file, not a function count:

- package `libc6 2.41-12+deb13u5`, `.deb` SHA-256 `0966fc3da1a26cc57647c68b5736f791b6e7eb498173a7993f63b6c89b4ed4f5`
- `usr/lib/aarch64-linux-gnu/libc.so.6`, 1,716,616 bytes, SHA-256 `8ca3645e66bacafe8f1f0d3a1919ec2b1f3931ec99015beec432a88ec5a4704e`
- section `.text`, file offset `0x219c0`, size `0x125d14`, 300,869 words
- **472 FMOV words in `.text`; 458 accepted; 14 refused.** Before the three changes: 396 accepted and 76 refused, and 396 + 76 = 472. The 62 that moved are 41 `fmov <Wd>, <Sn>` and 21 `fmov <Xd>, <Vn>.D[1]`.
- The 14 that stay refused are all FP-immediate moves - `fmov d31, #1.0` (6), `fmov s28, #1.0` (2), `fmov s30, #1.0` (2), `fmov s31, #1.0`, `fmov d30, #1.0`, `fmov d29, #10.0`, `fmov d27, #10.0` - refused by name in `crates/translation-core/tests/fp_move_arm64.rs`. An immediate is a different encoding, not a move between register files, so they are not a shortfall in the row above.
- What a word *is* comes from capstone, an independent disassembler, not from the engine under test. The accepted/refused split is the engine's own decode, which is the thing being measured.

In this run's cause table the SIMD and floating point decoder class is 38 sole and 110
affected functions, against 89 sole and 380 affected at `247ec72` in the cause table
below. That row covers SIMD classes this slice did not touch, so it bounds what FMOV
bought rather than measuring it. The decoder rows printed in the table below sum to 929
sole at `247ec72`; the same rows at this commit sum to 94 sole, and three of those classes
are now zero. The rest of the cause table moved as well, in the direction the coverage
total did, so the two runs are compared row by row in `blocker-report.json` rather than as
a whole.

## The same tree with the code map beside it, measured 2026-12-27 at `0313b87`

The step-3 change resolves an indirect call through a GOT slot the map records, so
this page carries the same tree measured twice: the unit offering above, which is
the instrument this page records, and the code map, which is the shape the runtime
uses. Both run over the same five manifests from `scripts/corpus.lock`.

| instrument | functions lowered | of | share |
| --- | --- | --- | --- |
| unit offering (the instrument above) | 1,292 | 9,325 | 13.9% |
| code map, GOT slots derived from the relocation tables | 1,399 | 9,325 | 15.0% |
| code map, the same slots removed (`--no-slots`) | 1,399 | 9,325 | 15.0% |
| code map, at `5895f9e`, after the branch validation asked reachability first | **1,545** | **9,325** | **16.6%** |

The third row is the control that makes the second one readable: the two map runs
are identical, so the slots move nothing here and the 107 functions between the map
and the unit offering belong to the map path, not to the slots. **No part of this
page attributes those 107 to slot resolution.**

**The count is the strict one: a function must pass the verdict and a clean word
scan.** The census records a function as lowered only when the runtime's verdict
accepts the body it actually lowers **and** the per-word scan finds no blocker word
in that body. Where the two disagree the census keeps the scan's answer, so a
function that translates while carrying a flagged word is not counted even though
the engine lowers it. At `a657d93` the same run over the same five manifests
records **405** such functions against a headline of 1,545, 361 of them in
`libc.so.6`, 32 in `libstdc++.so.6.0.33`, 10 in `libsqlite3.so.0.8.6` and 2 in
`libz.so.1.3.1`. The scan is static where the translator is not: it cannot prove a
flagged word dead, it can read a pool word as an instruction, and it does not know
which bodies the map splits at their call sites. So the engine lowers more than
this page's number, and this page reports the stricter count rather than the larger
one. The size of that gap moves with every lowering change, which is why it is
stated with the head it was measured at and not carried forward.

**The map rows were re-measured when the map's shape changed.** They read 1,372 at
`0313b87`, where the map held one region per function. Since the dispatcher loop
(#188, #192) a chain re-enters a caller at the instruction after its call, so the
map has to name a body at every address execution can enter and a body is split at
its call sites (#195). The same command at #198's head reads 1,399, all of
the movement in `libc.so.6` (318 to 345): a function whose callee returns is now a
map function that lowers, where before the return was an address the map did not
name. The unit-offering row is unchanged at 1,292 because that instrument does not
build a map; it was not re-run here.

Per library at #198's head, code map with the slots: `libc.so.6` 345 of
2,683, `libz.so.1.3.1` 11 of 88, `libsqlite3.so.0.8.6` 194 of 1,408, `libssl.so.3`
131 of 604, `libstdc++.so.6.0.33` 718 of 4,542.

**Re-measured 2026-12-27 at `5895f9e`: the branch validation was asking the wrong
question.** 1,399 becomes **1,545 of 9,325 (16.6%)**, and the movement is not
drift. The unit refused a branch on its body-relative offset before asking whether
the address it named was reachable, so a branch that leaves its body backwards to a
body the map holds was refused as an invalid target (#203). It now asks the address
first, the way `discover_unit_blocks` already did, and the refusals that were
correct stay: a backward branch below every region is still `InvalidBranchTarget`.

Per library at `5895f9e`: `libc.so.6` **489** of 2,683 (18.2%), `libz.so.1.3.1`
11 of 88, `libsqlite3.so.0.8.6` 194 of 1,408, `libssl.so.3` 131 of 604,
`libstdc++.so.6.0.33` **720** of 4,542 (15.9%). The 146 functions are 144 in
`libc.so.6` and 2 in `libstdc++.so.6.0.33`, which is the shape to expect from this
cause: libc is dense with calls to functions defined earlier in the same object,
and the small libraries have little to gain.

The 1,399 row above stays as the record of what the page said at #198's head, and
the difference between the two rows is one validation order, not coverage drift.

**The slots in the map run are a model, not a load.** Every library in this corpus
is refused by the runtime loader before it writes a relocation, because they carry
`TLS_TPREL64`, which is M5's; `scripts/blocker-report.py` therefore derives the
slots from the relocation tables and `real_coverage` prints, per library, that the
slots are a model of what the loader would write rather than a load. The runtime
path is unaffected: it records slots from the loader's own write. Per library the
model derives 77 slots for `libc.so.6`, 55 for `libz.so.1.3.1`, 1,386 for
`libsqlite3.so.0.8.6`, 786 for `libssl.so.3` and 1,585 for `libstdc++.so.6.0.33`,
against 13, 19, 90, 598 and 180 undefined functions in the same objects.

The command, run from the tree at `0313b87`:

```sh
./target/release/examples/real_coverage \
  --manifest libc6.manifest --manifest zlib1g.manifest \
  --manifest libsqlite3-0.manifest --manifest libssl3t64.manifest \
  --manifest libstdc++6.manifest --map [--no-slots]
```

The unit-offering row is `python3 scripts/blocker-report.py`, which is the command
this page already records. `docs/CALLS.md`'s step-3 section carries the per-site
classification of the 977 functions that still carry an indirect cause, and which
of those buckets is proved rather than bounded.

## The five-library corpus, measured 2026-12-26 at `247ec72`, with the unit stated above

**1,292 of 9,325 functions lower, 13.9%.** Per library:

| library | functions lowered | of | share |
| --- | --- | --- | --- |
| `libc.so.6` | 238 | 2,683 | 8.9% |
| `libz.so.1.3.1` | 11 | 88 | 12.5% |
| `libsqlite3.so.0.8.6` | 194 | 1,408 | 13.8% |
| `libssl.so.3` | 131 | 604 | 21.7% |
| `libstdc++.so.6.0.33` | 718 | 4,542 | 15.8% |
| **total** | **1,292** | **9,325** | **13.9%** |

Across the corpus: 9,444 of 514,929 instructions sit inside a lowered function
(1.8%). Distinct words: 93,852 of 100,788 lower; the translator accepts the
encoding of 493,984 of 514,929 occurrences (95.9%).

## The same tree with the previous tool: 1,291, and why it moved by one

The previous tool translated each function as a body of its own and declared any
`BL` whose target lay outside that body a cause without asking the translator. On
this tree it reports **1,291 of 9,325, 13.8%** — the figure the scoreboard has
carried since M3 landed. Both numbers are measured, on the same tree, over the
same corpus:

| tool | commit | functions lowered | of | share |
| --- | --- | --- | --- | --- |
| previous tool, function as its own body | `247ec72` | 1,291 | 9,325 | 13.8% |
| this tool, unit as stated above | `247ec72` | 1,292 | 9,325 | 13.9% |

**The instrument now asks the translator, and the answer is one function.** Of the
2,193 functions that were blocked on a call and nothing else, one lowers once the
callee is in the unit, 363 are re-attributed to a blocker inside the callee, and
1,829 still have a call whose target has no body to include. The re-attribution
is the useful part and it is visible in the cause table: system call affected
190 → 495, pair loads and stores 286 → 335, bitfield 730 → 952, indirect branch
828 → 992, branch outside 2,328 → 2,537.

The arithmetic in [`CALLS.md`](CALLS.md) and in
[`AUTONOMY.md`](AUTONOMY.md) — 1,291 plus 2,193 is 3,484, 37.4% — was performed
over the previous instrument, which could not see the callee, and it assumed that
including a callee makes a call pay. It does not: the callee has to lower too, and
in this corpus it usually does not. **The call mechanism's own share of the
corpus is one function.** M3's floor of 4,663 functions is therefore not
reachable by the call work, and the binding constraint is not the call rule: it is
the supported subset, which every body in a unit must satisfy, plus the indirect
branch at the end of every PLT stub, which is where 71% of direct calls go.

This is a result, not a defect in the measurement, and nothing here adjusts a
criterion to fit it.

## Two distributions, measured 2026-12-26 at `4582b14`

Corpus: `scripts/corpus-2.lock`, twenty libraries per distribution, closed before any
measurement, one library per upstream family. Debian trixie comes from
`main/binary-arm64/Packages.xz` sha256 `5b9a010e6730e4019e90fcb81c92ad59f061955890d691b7d111637d3f8d3dab`
(9,614,816 bytes); Ubuntu noble from `main` sha256
`4a1901e6124fb0a111f5dffc8f5c14474f449e2ecfa71f2eaf0b29917edb53f9` and `universe` sha256
`6df230cf5cfebcbd59e4e2713b8eed07dc0aaed66fb471ebf046cb70ccb07275`. The block beneath
each table lists, for every row, the package and the deb sha256 the run verified against that
lock, so a row can be checked back to the artifact the lock named. Both runs are on one vCPU of an
AMD EPYC 9655, started from empty reduction directories, and the peaks quoted are the tool's
own peak resident set, printed by the run.

**These are two blocks measured the same way, not two samples of one population, and their
function-level figures are not comparable with each other.** Each block was selected by
library size within its distribution, and one library dominates one of them, so the two
percentages answer "what does this engine do on this block" twice, not "which distribution
is easier". They are never pooled.

### Debian trixie, arm64

**21,142 of 230,306 functions lower end to end (9.18%).**

This is a **twenty-library block**, and the number is not a statement about a C
library: `libLLVM.so.22.1` alone is 45,170 of the 230,306 functions, and the
refusals there are dominated by vector and atomic instruction families. Measured
on `libc.so.6` the same engine lowers **2,594 of 2,683 (96.7%)**. The two are
different populations answering different questions; `docs/BETA-READINESS.md`
carries both beside the 30.0% that counts functions which are entered and
return, and no figure is ever quoted without its population and input set.

| library | functions lowered | of | share |
| --- | --- | --- | --- |
| `libLLVM.so.22.1` | 2,836 | 45,170 | 6.3% |
| `libopenvdb.so.10.0` | 5,839 | 42,323 | 13.8% |
| `libtorch_cpu.so.2.6` | 798 | 27,396 | 2.9% |
| `libfaust.so.2` | 2,947 | 27,327 | 10.8% |
| `libgo.so.22` | 1,567 | 21,042 | 7.4% |
| `librustc_driver-b0bb38b25ccad7b1.so` | 588 | 18,885 | 3.1% |
| `librustc_driver-9ebdff2db9a0848c.so` | 592 | 17,743 | 3.3% |
| `libgraphblas.so.7` | 5,070 | 17,097 | 29.7% |
| `libmupdf.so.25.1` | 283 | 2,532 | 11.2% |
| `libwebkit2gtk-4.1.so.0` | 49 | 2,259 | 2.2% |
| `libwireshark.so.18` | 184 | 2,034 | 9.0% |
| `libQt6WebEngineCore.so.6` | 208 | 1,648 | 12.6% |
| `libQt5WebEngineCore.so.5` | 98 | 1,380 | 7.1% |
| `librocblas.so.0` | 20 | 1,088 | 1.8% |
| `libWPEWebKit-2.0.so.1` | 6 | 930 | 0.6% |
| `librocsolver.so.0` | 2 | 721 | 0.3% |
| `librocsparse.so.0` | 46 | 602 | 7.6% |
| `libamd_comgr.so.2` | 4 | 60 | 6.7% |
| `librccl.so.1` | 4 | 42 | 9.5% |
| `librocrand.so.1` | 1 | 27 | 3.7% |
| **total** | **21,142** | **230,306** | **9.18%** |

The artifact behind each row, as the lock names it and as the run verified it:

| library | package | SHA-256 of the `.deb` | functions measured |
| --- | --- | --- | --- |
| `libLLVM.so.22.1` | libllvm22 1:22.1.8-1~deb13u5 | `72d9f9f9a9fa15bb705b4e2a06306fc57b1bd7dead7c1228ee54e5ab0d074992` | 45,170 |
| `libopenvdb.so.10.0` | libopenvdb10.0t64 10.0.1-2.3+b1 | `678e859c8dbf57bbea4a3fb9084ad1963fc7865939a7fa86a7cbb36aa8aa2226` | 42,323 |
| `libtorch_cpu.so.2.6` | libtorch2.6 2.6.0+dfsg-7 | `9a94fdfbaf3c5c19390e91f9661c7c83fb839ff648f1e789f27c551b9575d2dc` | 27,396 |
| `libfaust.so.2` | libfaust2t64 2.79.3+ds-2 | `cba12d14610528a99ee36da48b830ef5bd2a2b73285d02961c995b4ef88d2200` | 27,327 |
| `libgo.so.22` | libgo22 13.3.0-16 | `ba2ba9d4d4abb24df464836ad55e7cf12d605a06835aa479bce0ff33772da351` | 21,042 |
| `librustc_driver-b0bb38b25ccad7b1.so` | libstd-rust-1.85 1.85.1+dfsg1-1+deb13u1 | `e3edb07a8e8f6e428f07bf366f1006f00223d204a5ff9938675ff192e9dde3a7` | 18,885 |
| `librustc_driver-9ebdff2db9a0848c.so` | libstd-rust-web-1.96 1.96.0+dfsg1-1~deb13u1+b1 | `2a868c98376f61b7e253226f9ffdc738ac099c5ed61313928af90b097d398855` | 17,743 |
| `libgraphblas.so.7` | libgraphblas7 7.4.0+dfsg-2 | `c4ee4f77f542839019cd84de6d068a0fb6a6ffffa4d05c8232d67b104426a086` | 17,097 |
| `libmupdf.so.25.1` | libmupdf25.1 1.25.1+ds1-6+deb13u1 | `011f807040c884882da3fab68fca0a9002c9336451934c89c3e8309f9682ebb7` | 2,532 |
| `libwebkit2gtk-4.1.so.0` | libwebkit2gtk-4.1-0 2.52.6-1~deb13u1 | `6b979316beb0b582ae513999a70353db1c917e2c3a25366182fc54a199e52d4a` | 2,259 |
| `libwireshark.so.18` | libwireshark18 4.4.19-0+deb13u1 | `bfe7f6e178d775c84cb173ed73cb0a9c0ab55c8b3e6aebfb6d248aa16dcb6211` | 2,034 |
| `libQt6WebEngineCore.so.6` | libqt6webenginecore6 6.8.2+dfsg-4 | `503e724f0b1f2c15bc83c91a2e35bf678b987946de5699423eb78b89e0d9b0f3` | 1,648 |
| `libQt5WebEngineCore.so.5` | libqt5webenginecore5 5.15.18+dfsg-2+b1 | `5fc9f1fdf9d5a8c37a53e70dd012e124f763e280b58f00b82dec9022bcb471ea` | 1,380 |
| `librocblas.so.0` | librocblas0 5.5.1+dfsg-7 | `bf4aef420b13894dd886da414c6b6ac43727631ee31edac6cab4939f7c715638` | 1,088 |
| `libWPEWebKit-2.0.so.1` | libwpewebkit-2.0-1 2.48.3-1 | `fbd92fae61ed7fc06c00b7ff6d92ca3a988412ecba23d803d763758da455e2ef` | 930 |
| `librocsolver.so.0` | librocsolver0 5.5.1-7 | `123a329aab1724ebcaeba617631cc151e47f8a191e4e6242b594f64bda11f513` | 721 |
| `librocsparse.so.0` | librocsparse0 5.7.1-6 | `d43dbffc3a592088fa81738c1855bc4de3b614e7d20abbc307f0ff5e896268c7` | 602 |
| `libamd_comgr.so.2` | libamd-comgr2 6.0+git20231212.4510c28+dfsg-3+b2 | `c8e5a5edc8825ac96430d047b6e1c14046ff651a720ac6fb2be3bc22882fe50f` | 60 |
| `librccl.so.1` | librccl1 5.4.3-3+b1 | `9bc655ff2af68dda6ac05be62f85bc47c48dbc8930d91457159c376d246bcdff` | 42 |
| `librocrand.so.1` | librocrand1 5.7.1-6 | `2281060494f5ed6ba8e29a703fb1b5218796d54577bc98d869c4a4e5e84559e3` | 27 |

| step | fix | adds | base after |
| --- | --- | --- | --- |
| 0 | none: end to end before any cause is fixed | - | 21,142 |
| 1 | direct call (BL) to a target with no body in the unit | +40,905 | 62,047 |
| 2 | direct branch (B/B.cond/CBZ/TBZ) outside the unit | +34,991 | 97,038 |
| 3 | decoder refuses: loads and stores / register, unsigned immediate | +16,081 | 113,119 |
| 4 | indirect branch or call (BR/BLR) | +17,066 | 130,185 |
| 5 | decoder refuses: loads and stores / pair | +14,697 | 144,882 |
| 6 | decoder refuses: loads and stores / register, unscaled, pre/post-indexed or unprivileged | +14,237 | 159,119 |
| 7 | decoder refuses: data processing immediate / bitfield | +11,813 | 170,932 |
| 8 | decoder refuses: loads and stores / literal | +11,639 | 182,571 |
| 9 | decoder refuses: data processing register / add/subtract, shifted register | +11,900 | 194,471 |
| 10 | decoder refuses: SIMD and floating point / data processing | +8,665 | 203,136 |
| 11 | decoder refuses: data processing register / conditional select or compare | +8,156 | 211,292 |
| 12 | decoder refuses: data processing immediate / logical immediate | +4,245 | 215,537 |

Instruction occurrences inside the lowered functions: 133,515 of 28,612,770 (0.5%). The translator accepts the encoding of 26,619,367 of 28,612,770 instruction occurrences (93.0%). Distinct encodings: 2,647,614 of 2,823,208.

**How much of this block's blockage is structural.** The unit here is the one this page
defines above, and it is not a single function: each function is offered as its own body and
as a unit with the function at every direct `bl` target that is a function in the same
library, one level deep, and it counts as lowered if either offer is accepted. A structural cause in this paragraph is one of three:
a direct call whose target has no body in the unit, a direct branch outside the unit, or an
indirect branch or call. Everything else is an instruction cause, which is the decoder
refusing an encoding.

Counted that way, of the 227,799 functions the census attributes on this block, 155,273
carry at least one structural cause and 51,384 are blocked only by instruction causes; the
remaining 21,142 are the functions that lower. The two blocked categories are exclusive by
construction: a function counted in the second carries no structural cause at all, and the
three figures sum to the denominator.

This row is derived, not printed. It was counted from the per-function blocker sets at
`4582b14` by classifying each cause as structural or instruction against the three named
above, and the tool does not emit it yet, so it has no line of run output behind it the way
the other tables do. The denominator is the functions the census attributes rather than the
block's 230,306, because a function with no named cause is attributed to nothing.

Wall time 11.9 s over the twenty libraries. Largest peaks: `librocsolver.so.0` 1,516 MiB,
`librocsparse.so.0` 1,188, `librocblas.so.0` 442, `librccl.so.1` 280, `libtorch_cpu.so.2.6` 249,
every other library under 200 MiB; the merged report peaks at 160 MiB.

### Ubuntu noble, arm64

**225,416 of 1,215,562 functions lower end to end (18.54%).**

| library | functions lowered | of | share |
| --- | --- | --- | --- |
| `libdeal.ii.g.so.9.5.1` | 186,896 | 939,197 | 19.9% |
| `libnode.so.109` | 8,205 | 51,297 | 16.0% |
| `libpcl_features.so.1.14` | 10,611 | 50,173 | 21.1% |
| `libLLVM-17.so.1` | 4,321 | 39,448 | 11.0% |
| `libqgis_core.so.3.34.4` | 3,296 | 26,131 | 12.6% |
| `libgo.so.22` | 1,566 | 21,038 | 7.4% |
| `liboclgrind-21.10.so` | 1,137 | 18,990 | 6.0% |
| `libgraphblas.so.7` | 5,072 | 17,097 | 29.7% |
| `libdigikamcore.so.8.2.0` | 1,171 | 14,045 | 8.3% |
| `librustc_driver-a5a0b7023ef860c2.so` | 420 | 10,779 | 3.9% |
| `libgnudatalanguage.so.0` | 604 | 8,951 | 6.7% |
| `libgromacs.so.8` | 1,254 | 6,567 | 19.1% |
| `libQt6WebEngineCore.so.6` | 141 | 2,404 | 5.9% |
| `libwebkit2gtk-4.1.so.0` | 39 | 2,232 | 1.7% |
| `libQt5WebKit.so.5` | 341 | 2,218 | 15.4% |
| `libwireshark.so.17` | 171 | 1,869 | 9.1% |
| `libQt5WebEngineCore.so.5` | 106 | 1,602 | 6.6% |
| `libmpich.so.12` | 61 | 1,458 | 4.2% |
| `libamd_comgr.so.2` | 4 | 60 | 6.7% |
| `libRusticlOpenCL.so.1` | 0 | 6 | 0.0% |
| **total** | **225,416** | **1,215,562** | **18.54%** |

The artifact behind each row, as the lock names it and as the run verified it:

| library | package | SHA-256 of the `.deb` | functions measured |
| --- | --- | --- | --- |
| `libdeal.ii.g.so.9.5.1` | libdeal.ii-9.5.1 9.5.1-2build3 | `54e2332ad6da006086a48980ebc2578aa4e9bfa44fdf79066d90309ee5ca6d2c` | 939,197 |
| `libnode.so.109` | libnode109 18.19.1+dfsg-6ubuntu5 | `1d705b50d55cc8b7ad7ac24602665b77d2d0338a5858e1f547e03305175cb928` | 51,297 |
| `libpcl_features.so.1.14` | libpcl-features1.14 1.14.0+dfsg-1 | `ddfda16d8a4aa2fba3c8fcc08e862db1c05e70d5b63cf566dc224025ee0c02fa` | 50,173 |
| `libLLVM-17.so.1` | libllvm17t64 1:17.0.6-9ubuntu1 | `aa1c6daed97b7579ccc2779b43b53adc16ac5efb187f5379bb1b8f897c742b3e` | 39,448 |
| `libqgis_core.so.3.34.4` | libqgis-core3.34.4t64 3.34.4+dfsg-4build2 | `a874bb853d59266b4ef916d7e22bdaef4b010a4f75a3ff1c50a1faea4e8183e7` | 26,131 |
| `libgo.so.22` | libgo22 13.2.0-23ubuntu4 | `e9661d41af01fd963af5a34147a148f1d0668d868dd9665eda8ac8bbae313f5a` | 21,038 |
| `liboclgrind-21.10.so` | liboclgrind-21.10t64 21.10-4 | `3fe1c704f41ea1a1e21a4c7e4b43287c52d3bc03bf9ac60508ff34dcdee85cff` | 18,990 |
| `libgraphblas.so.7` | libgraphblas7 7.4.0+dfsg-1build1 | `30aa29586e4afb5dc35a8707bda365f7509c7dae6b2434159b28619699b49a3f` | 17,097 |
| `libdigikamcore.so.8.2.0` | digikam-private-libs 4:8.2.0-0ubuntu6 | `071a4dd8ddcdda06ce291260469fe31dead20695bcf1206806e764656212a599` | 14,045 |
| `librustc_driver-a5a0b7023ef860c2.so` | libstd-rust-1.75 1.75.0+dfsg0ubuntu1-0ubuntu7 | `8f70a414e93e6b6b98414050dcbcd03eb2b996337de1e187d4637ecc8101f041` | 10,779 |
| `libgnudatalanguage.so.0` | libgnudatalanguage0 1.0.4-1build6 | `cd210f9200b3f230408b5b170163e0c7fe141408c59fa6b791c6bbefeaed8b0d` | 8,951 |
| `libgromacs.so.8` | libgromacs8 2023.3-1ubuntu3 | `d2b7023fae61d3f4f80dc7dcb55cbfb4c8f7d5b5cf948de8f17c716972074472` | 6,567 |
| `libQt6WebEngineCore.so.6` | libqt6webenginecore6 6.4.2-final+dfsg-12ubuntu9 | `794269fb4ea54df4210df8b0fc6088b831b92d01dd717ce8d13b38592b55daf6` | 2,404 |
| `libwebkit2gtk-4.1.so.0` | libwebkit2gtk-4.1-0 2.44.0-2 | `22536f06b9de149c7457da6ab1c8b4af303af9fbd9a566d12d3138b561322dfe` | 2,232 |
| `libQt5WebKit.so.5` | libqt5webkit5 5.212.0~alpha4-36 | `f933b9203482d6da843c1dbf77256b32802196bb031b1634fffe3589fa05e762` | 2,218 |
| `libwireshark.so.17` | libwireshark17t64 4.2.2-1.1build3 | `8eb66ff6d451cba0e9bd91c37979b965748afca54c785b58c196eec1797a8cf0` | 1,869 |
| `libQt5WebEngineCore.so.5` | libqt5webenginecore5 5.15.16+dfsg-3 | `902f765a02db86cf173262c26371a9ba01cd815295490d4a4fd6141702109c9d` | 1,602 |
| `libmpich.so.12` | libmpich12 4.2.0-5build3 | `9325b96e5cb2d8d7349262500e2b30274e0b688511365772b374486a773a82b6` | 1,458 |
| `libamd_comgr.so.2` | libamd-comgr2 6.0+git20231212.4510c28+dfsg-3build2 | `f63069b48ec350ed3771e254bcabdad1ade1a14918a0125c0c1405a1373e8cdf` | 60 |
| `libRusticlOpenCL.so.1` | mesa-opencl-icd 24.0.5-1ubuntu1 | `dc8264352ea32cbd0f33d18c661ffc4d7f53f78f83bc2fffe0a63edc7d4385f8` | 6 |

Concentration, a labelled view of the same block and not a second corpus: `libdeal.ii.g.so.9.5.1`
holds 939,197 of the 1,215,562 functions and 186,896 of the
225,416 lowered. Without it the same block is **38,520 of 276,365 functions
(13.94%)**, all three numbers recomputed from the per-library rows rather than a
percentage subtracted from a percentage.

| step | fix | adds | base after |
| --- | --- | --- | --- |
| 0 | none: end to end before any cause is fixed | - | 225,416 |
| 1 | direct call (BL) to a target with no body in the unit | +590,878 | 816,294 |
| 2 | decoder refuses: loads and stores / register, unsigned immediate | +61,018 | 877,312 |
| 3 | indirect branch or call (BR/BLR) | +50,238 | 927,550 |
| 4 | direct branch (B/B.cond/CBZ/TBZ) outside the unit | +44,936 | 972,486 |
| 5 | decoder refuses: data processing immediate / bitfield | +42,813 | 1,015,299 |
| 6 | decoder refuses: SIMD and floating point / data processing | +33,787 | 1,049,086 |
| 7 | decoder refuses: loads and stores / pair | +30,843 | 1,079,929 |
| 8 | decoder refuses: loads and stores / literal | +17,517 | 1,097,446 |
| 9 | decoder refuses: loads and stores / register, unscaled, pre/post-indexed or unprivileged | +13,606 | 1,111,052 |
| 10 | decoder refuses: data processing register / add/subtract, shifted register | +13,738 | 1,124,790 |
| 11 | decoder refuses: data processing register / conditional select or compare | +14,741 | 1,139,531 |
| 12 | decoder refuses: data processing immediate / logical immediate | +10,670 | 1,150,201 |

Instruction occurrences inside the lowered functions: 2,312,826 of 87,485,423 (2.6%). The translator accepts the encoding of 83,605,548 of 87,485,423 instruction occurrences (95.6%). Distinct encodings: 7,211,807 of 7,659,330.

Wall time 182.1 s over the twenty libraries. Largest peaks: `libdeal.ii.g.so.9.5.1` 1,395 MiB,
`libgraphblas.so.7` 172, `libLLVM-17.so.1` 170, `libQt6WebEngineCore.so.6` 144, every other
library under 130 MiB; the merged report peaks at 632 MiB.

### How these two blocks were run

One library at a time, then merged: for each manifest
`real_coverage --manifest <lib>.manifest --reduce <lib>.reduced`, then
`real_coverage --reduced <the twenty> --top 12 --json-out <dist>.json`. A reduction keeps the
per-function blocker sets and the distinct-word histogram and drops the code, which is what
lets twenty libraries be measured on a machine that cannot hold them at once. **That is not
an optimisation: the single-process form does not run here at all.** Given all twenty trixie
manifests in one process, the kernel killed it at 1,824 MiB after 1.7 s. The split is
lossless: five reductions merged give byte-identical totals, causes and greedy steps to a
direct run of the same five manifests, example strings included.

Two details a reader reproducing this needs. The example function printed for a cause is the
smallest function name carrying it, a total order, so reordering the corpus or the reduced
files does not change the report; before that rule the example depended on the order the
files were read in. And the instruction figure is the translator's acceptance, not the
decoder's: the tally translates `word ++ ret` and counts a success or an out-of-range branch
target, which is a stricter test than decoding. On this corpus the two agree word for word,
which the reviewer checked by decoding every word of the same reductions and getting the
same pair.

## Previous measurement, 2026-12-26 at `5474966`, previous tool

Recorded before the unit existed, and kept as history. With the previous tool:

| library | functions lowered | of | share |
| --- | --- | --- | --- |
| `libc.so.6` | 237 | 2,683 | 8.8% |
| `libz.so.1.3.1` | 11 | 88 | 12.5% |
| `libsqlite3.so.0.8.6` | 194 | 1,408 | 13.8% |
| `libssl.so.3` | 131 | 604 | 21.7% |
| `libstdc++.so.6.0.33` | 718 | 4,542 | 15.8% |
| **total** | **1,291** | **9,325** | **13.8%** |

Its cause table read: 2,193 sole / 4,894 affected for a direct call to another
function, 1,206 / 2,328 for a branch outside the function, 389 / 730 for bitfield,
291 / 828 for indirect, 230 / 567 for conditional select, 184 / 286 for pair,
167 / 190 for system call, 101 / 322 for SIMD, 94 / 211 for load/store unsigned
immediate and 82 / 391 for load/store unscaled. Its greedy order started at
1,291 + 2,193 = 3,484, 37.4%.

## Previous measurement, 2026-12-25, single library

The earlier single-library page recorded 234 of 2,683 functions on
`libc6_2.41-12+deb13u6`, 1,850 instructions inside them, and 29,735 of 32,240
distinct words. Running the previous tool against the tree at that commit
(`fdf5dd0`) reproduces those numbers exactly: 234, 1,850 and 29,735 of 32,240;
this tool cannot be built there, for the reason given under the baselines. The
current code gives 238 because PR #71, which landed thirteen minutes after that
measurement, lowered the add form of a compare; the four functions are that
change and the one the unit adds. The weighted-occurrence line differs by 0.2%
(132,874 against 133,149 at the same commit), which is small enough to be a
difference in how overlapping symbols are counted and is recorded here rather
than smoothed over.

## Baselines, each labelled with the tool that produced it

| tool | commit | functions lowered | of | share |
| --- | --- | --- | --- | --- |
| previous tool | `5474966` | 1,291 | 9,325 | 13.8% |
| previous tool | `d8fb7d8` | 1,291 | 9,325 | 13.8% |
| this tool | `d8fb7d8` | 1,292 | 9,325 | 13.9% |
| previous tool | `247ec72` | 1,291 | 9,325 | 13.8% |
| this tool | `247ec72` | 1,292 | 9,325 | 13.9% |

**The new tool cannot be built at `5474966`, so that tree carries only the old
tool's number.** `TranslationUnit`, `UnitBody` and `translate_unit` landed in
`d8fb7d8`, and `d8fb7d8` is not an ancestor of `5474966`, which is 82 commits
behind `247ec72`. Building this tool at `5474966` fails with "no `TranslationUnit`
in the root" and "no method named `translate_unit` found for struct
`TranslatorBackend`". The baseline at that tree therefore cannot be restated with
this instrument: the premise that it could was wrong, and that is recorded here
rather than worked around by measuring a different tree and calling it the same
one. `d8fb7d8` is the tree where both tools can be built, so it carries both
numbers and is the honest point of comparison for the instrument change.

## What to build next, ranked by functions unlocked

Every function's full set of causes is collected, by decoding every word rather
than stopping at the first one. *Sole* means the cause is the only thing blocking
that function, so fixing it lowers the function immediately. *Affected* means the
cause appears somewhere in the function's set and may sit behind other blockers.

| sole | affected | cause |
| --- | --- | --- |
| 1,829 | 5,022 | direct call (`BL`) to a target with no body in the unit |
| 1,216 | 2,537 | direct branch (`B`/`B.cond`/`CBZ`/`TBZ`) outside the unit |
| 345 | 952 | decoder refuses: data processing immediate / bitfield |
| 281 | 992 | indirect branch or call (`BR`/`BLR`) |
| 201 | 655 | decoder refuses: data processing register / conditional select or compare |
| 168 | 495 | system call (`SVC`) |
| 129 | 335 | decoder refuses: loads and stores / pair |
| 89 | 380 | decoder refuses: SIMD and floating point / data processing |
| 83 | 447 | decoder refuses: loads and stores / register, unscaled, pre/post-indexed or unprivileged |
| 82 | 196 | decoder refuses: data processing register / logical, shifted register |

Greedy order, each step assuming the previous ones are fixed:

| step | fix | adds | running share |
| --- | --- | --- | --- |
| 1 | direct call (`BL`) to a target with no body in the unit | +1,829 | 3,121 of 9,325 (33.5%) |
| 2 | direct branch outside the unit | +2,045 | 5,166 of 9,325 (55.4%) |
| 3 | indirect branch or call (`BR`/`BLR`) | +648 | 5,814 of 9,325 (62.3%) |
| 4 | data processing immediate / bitfield | +576 | 6,390 of 9,325 (68.5%) |
| 5 | data processing register / conditional select or compare | +486 | 6,876 of 9,325 (73.7%) |
| 6 | system call (`SVC`) | +383 | 7,259 of 9,325 (77.8%) |
| 7 | SIMD and floating point / data processing | +322 | 7,581 of 9,325 (81.3%) |
| 8 | loads and stores / register, unscaled, pre/post-indexed | +324 | 7,905 of 9,325 (84.8%) |
| 9 | loads and stores / pair | +292 | 8,197 of 9,325 (87.9%) |
| 10 | data processing immediate / logical immediate | +244 | 8,441 of 9,325 (90.5%) |

**This table is a recorded run, not a remembered one.** Run on 2026-12-26 inside a
checkout of `defba0a` with `python3 scripts/blocker-report.py --cache <empty
directory>`: one vCPU of an AMD EPYC 9655, wall time 0.9 s, peak resident 36 MiB.
It started at 1,292 of 9,325, and the base after each step is the running share
printed above. Runs from four separate empty cache directories produced
byte-identical `blocker-report.json`, and the starting base and per-library split
match the result section: 238 of 2,683, 11 of 88, 194 of 1,408, 131 of 604, 718 of
4,542.

**No step of this run produces 6,254.** `docs/BITFIELD.md` quoted step 4 as 6,830
on a base of 6,254. No step here has a base of 6,254, and the base after step 4 is
6,390, so the comparison in that page is withdrawn rather than adjusted.

**The first row is an upper bound in a way the previous page did not say.** A
function counted under it has a call whose target has no body in the unit, and
what that call needs is not always the call rule: 71% of those calls reach a PLT
stub, which ends in `br x17` and needs an indirect branch; the rest reach a local
function whose extent the symbol table does not give, so the corpus cannot say
what that body would cost. The row is a ranking of what stands in the way, not a
promise that one change collects it.

## What this says about the plan

The largest cause is still the one-function call contract, and the second is
still the branch that leaves the body, but the size of the first step is now
measured rather than predicted: the call mechanism lowers one function of the
2,193 the previous instrument attributed to it, because every callee body in the
unit must also lower. The decoder gaps behind those two — bitfield (+576 in the
greedy order), system calls (+383), and the SIMD and load/store families — are
what the corpus actually needs next, and they are cheap compared with the
rewrite the call work already paid for: a bitfield family is a decoder addition,
and it is the third-largest step in the table.

## Where the two views disagree

Two functions, both in `libc.so.6`, where the translator refuses the unit and no
reachable word explains it:

```text
libc.so.6:cnd_init does not lower (invalid ARM64 branch target 0xffffffffffff5460), but no single word explains it
libc.so.6:wcscspn does not lower (invalid ARM64 branch target 0xfffffffffffff1a0), but no single word explains it
```

**This is a defect in the engine, not a divergence between two tools, and the
word scan is the side that is right.** The number in the message is not an address
in the image: it is the callee's address minus the calling body's base. `cnd_init`
is at `0x8fa00` and its `bl` at `0x8fa10` targets `pthread_cond_init` at `0x84e60`,
which is `-0xaba0`, printed as `0xffffffffffff5460`; `wcscspn` at `0xa73a0` targets
`wcschr` at `0xa6540`, which is `-0xe60`. Both targets are inside the image, both
are inside the unit, and both are reached from the entry.

The refusal is at `crates/translation-core/src/translator.rs:259`: it computes
`(index as i64) * 4 + displacement`, a displacement from the body's own base,
returns `InvalidBranchTarget` when that is negative, and only then asks whether
`base + target` is an address in the unit. For a call the value is the callee
minus the base, so **every call into a body that starts below the calling body's
base is refused**, and the error carries the difference instead of the address.
The same arithmetic appears at `:401` in `discover_unit_blocks`, where a branch
into another body should be a block boundary in either direction, and at `:1159`
in `branch_fixup_target`, where `base + target as u64` is the wrapped sum. The
defect is in the unit translation merged in #91, and it is more than a line:
removing the two negative checks lets the unit through and then trips the fixup.

A minimal reproduction, run rather than read: two bodies, `movz x0, #123; ret` and
a caller that `bl`s it, translated as one unit, is **accepted** when the callee
sits above the caller at `0x2000` and **refused** with
`InvalidBranchTarget { target: -4096 }` when it sits below at `0x1000` — the same
unit with one displacement sign changed. The corpus's two functions are that case
with real symbols.

So the scan did not miss a refusal in dead code: it found no cause, correctly,
because there is none. Every other blocked function in the corpus has a named
cause.
