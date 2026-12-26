# Coverage on real compiled AArch64

The committed coverage fixture answers one question: does the decoder handle
every instruction in a file we wrote. It cannot answer the question a reader
actually has, which is how much of real compiled AArch64 this engine handles,
and which missing feature would add the most. This page records that
measurement, what it does not mean, how to reproduce it, and what to build next
in what order.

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

## Two distributions, measured 2026-12-26 at `4582b14`

Corpus: `scripts/corpus-2.lock`, twenty libraries per distribution, closed before any
measurement, one library per upstream family. Debian trixie comes from
`main/binary-arm64/Packages.xz` sha256 `5b9a010e6730e4019e90fcb81c92ad59f061955890d691b7d111637d3f8d3dab`
(9,614,816 bytes); Ubuntu noble from `main` sha256
`4a1901e6124fb0a111f5dffc8f5c14474f449e2ecfa71f2eaf0b29917edb53f9` and `universe` sha256
`6df230cf5cfebcbd59e4e2713b8eed07dc0aaed66fb471ebf046cb70ccb07275`. Every library row
carries the deb sha256 the run verified against that lock. Both runs are on one vCPU of an
AMD EPYC 9655, started from empty reduction directories, and the peaks quoted are the tool's
own peak resident set, printed by the run.

**These are two blocks measured the same way, not two samples of one population, and their
function-level figures are not comparable with each other.** Each block was selected by
library size within its distribution, and one library dominates one of them, so the two
percentages answer "what does this engine do on this block" twice, not "which distribution
is easier". They are never pooled.

### Debian trixie, arm64

**21,142 of 230,306 functions lower end to end (9.18%).**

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

## Result, measured 2026-12-26 at `247ec72`, unit as stated above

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
