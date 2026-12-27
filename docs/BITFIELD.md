# The bitfield family (v1.1 M3b): specification

**Written 26 December 2026, before any of it is built.** The numbers below are
quoted from `docs/COVERAGE.md` at `1b1a1c9`, which records a measurement at
`5474966` on the corpus pinned in `scripts/corpus.lock`. Two numbers are the
planner's own and are labelled where they appear.

**Added later the same day: this document is the pre-instrument specification.**
The coverage instrument changed on 26 December 2026 - it now translates a unit
containing the callee - and the current numbers are in `docs/COVERAGE.md` at
`2a7d8c7`: 1,292 of 9,325 lower, and the bitfield row is **345 sole, 952 affected**. The tables and
arithmetic below are kept as the measurement this analysis was written against,
because what changed is the instrument's counting, not the family: the instruction
list, the twelve aliases and the classifier this specification defines are the same
under either measurement. **The pass number is 345, restated from 389**, and it lives
in `docs/ROADMAP.md`'s M3b section with the restatement recorded; wherever this page
says 389 it is quoting the old measurement, not setting the current bar.

**The pick, in one line:** v1.1 M3b, the bitfield family (`SBFM`/`UBFM`/`BFM`
and the twelve aliases built on them), because the coverage ranking prices it at
**+576 functions** and prices the roadmap's next milestone, M4 syscalls, at
**+383** (`docs/COVERAGE.md` at `2a7d8c7`; the pre-instrument run at `0a46ada`
priced the same two at +576 and +185) — the roadmap order and the numbers
disagree, and this plan follows the numbers. **The owner decided the insertion on 26 December 2026**, so this is not
a proposal waiting on anyone: M3b is in v1.1, before M4.

## Why this one, and where the roadmap disagrees with the ranking

`docs/ROADMAP.md` orders v1.1: M1 relocations (landed), M2 symbol binding (landed,
`41db9b1`), M3 inter-function calls (in flight), M4 syscall surface, M5 TLS, M6
register allocation, M7 a real library runs unmodified. Nothing in that list is a
decoder-coverage milestone; the coverage work of v0.6 through v0.9 was not in the
plan either, and the roadmap says so.

The ranking in `docs/COVERAGE.md` ("What to build next, ranked by functions
unlocked") says, after the three call causes that M3 removes:

**These two rows are the current instrument's, and they are the ones this page cites.**
They are `docs/COVERAGE.md` at `2a7d8c7`, the commit where that table lives. The
pre-instrument run at `0a46ada` carried the same two causes at +576 to 6,830 (73.2%) and
+185 to 8,589 (92.1%); **those two rows are withdrawn**, and no page here cites them. The
bitfield marginal is +576 in both runs, and what moved is the base it is added to, 6,254 at
`0a46ada` against 5,814 at `2a7d8c7`, because the two instruments disagree from their first
step (3,484 against 3,121). The figures are a record rather than a reading: `docs/COVERAGE.md`
at `2a7d8c7` carries this table, and the run behind it is recorded in that file at
`65e426d`, as a run at `defba0a`. The pre-instrument base of 6,254 is produced by no step of
that run, and the record cannot be reproduced from the tree at `5474966`, which carries
neither the recorded run nor the example that prints a greedy order. The cause of the
difference between the two instruments is not established by this record. What would
settle it is a run of the old tree at `0a46ada` over the same corpus, recorded the way the
current one is.

| greedy step | cause | functions added | running share |
| --- | --- | --- | --- |
| 4 | decoder refuses: data processing immediate / bitfield | +576 | 6,390 of 9,325 (68.5%) |
| 6 | system call (`SVC`) | +383 | 7,259 of 9,325 (77.8%) |

**The argument is made in `sole`, not in the greedy order.** In the census, 345 functions
are blocked solely by the bitfield family and 168 solely by the system call surface, so the
family is worth 2.1× the milestone the roadmap orders next on the measure that does not
depend on an order. The greedy marginals above are not the argument: a marginal
computed in a sequence cannot justify the sequence, which is why the roadmap states this
choice in `sole` too.

The rest of the case for taking the bitfield family first:

1. **It is worth 2.1× the milestone the roadmap orders next** in sole, on the corpus the
   project already measures, by the census the project already publishes.
2. **It is cheaper than M4.** The family needs a decoder case, an interpreter
   case and a lowering path built from primitives the encoder already has
   (`shift_immediate`, `and_immediate`, `mov_imm64`, `alu_register`). M4 needs a
   trap path from translated code into host syscalls, a guest/host ABI mapping,
   and a decision about `mmap` against guest memory that is "virtual and never a
   host pointer" (`docs/ROADMAP.md`, ground rule 3). It is the more dangerous of
   the two and the smaller.
3. **Coverage gates the release gate's own number.** M7 measures "the share of
   functions that run end to end". A function that does not translate cannot run,
   so a syscall surface bought before coverage buys fewer runnable functions per
   unit of work.

The argument against, stated so it is not lost: M4 is on the critical path for
M7 in a way coverage is not — a lowered function that calls `mmap` still does not
run — and the roadmap put syscalls before TLS and register allocation for that
reason. This plan does not reorder M4 behind M5 or M6; it inserts one milestone
in front of M4 and leaves the rest of the order alone.

**What would change the answer:** a re-measurement after M3 that moves the
bitfield row's sole count below about 180, which is where it stops being worth
more than M4. That is not what the record says today, and the step-0 measurement
re-checks it.

**The decision is taken.** The owner approved the insertion on 26 December 2026,
and the same day corrected what the release is for: not a comparison with the
releases before it, but what the project does and the shift it makes, shipped as
a beta and then a stable. What that means as a number, and the floor the
milestone criteria already guarantee, are in [`ROADMAP.md`](ROADMAP.md) under
"The shift, and the number that has to exist to prove it". The
argument above stays in the document because it is the reasoning the next plan
inherits, not because the question is still open; nothing here waits on a
decision any more.

## Goal

One question, answered with data: **once the bitfield family is decoded,
interpreted and lowered, how many of the functions the report blocks on a
bitfield word now translate, and does every form the engine accepts agree with
the interpreter and with an independent emulator?**

"Translate" keeps the meaning `docs/COVERAGE.md` gives it: every instruction in
the function is in the supported subset and lowers. It does not mean the function
runs, and this milestone does not change that.

## What exists today, and what each part cannot do

Every claim in this section is checkable against the tree at `1b1a1c9`.

- **`crates/translation-core/src/arm64.rs:1480-1503` — the only decoding of this
  family.** It accepts a word only when `sf == 1`, bit 22 (`N`) is 1, the opcode
  field is `UBFM` or `SBFM`, and then only three aliases: `LSR` (`imms == 63`),
  `LSL` (`immr == (imms + 1) & 63`), `ASR` (`SBFM`, `imms == 63`). Everything else
  in the family falls through to `arm64.rs:1707`, `Err(UnsupportedInstruction)`.
  It cannot decode: any 32-bit form (`sf == 0`), `BFM` in either width, or any
  `SBFM`/`UBFM` whose `immr`/`imms` are not one of those three shapes — which
  includes `SXTB`, `SXTH`, `SXTW`, `UXTB`, `UXTH`, `UBFX`, `SBFX`, `UBFIZ`,
  `SBFIZ`, `BFI`, `BFC` and `BFXIL`.
- **Measured, on the pinned corpus, by the planner:** of 4,394 words in the
  family inside the corpus's exported functions, **1,485 are accepted today and
  every one of them disassembles to `lsl`, `lsr` or `asr` — the three 64-bit
  shift aliases — and the other 2,909 are refused.** By opcode the refused words
  are **1,543 `SBFM`, 1,096 `UBFM` and 270 `BFM`**, which sums to the 2,909. By
  mnemonic the largest single form is `sxtw`, 1,147 words in 546 functions, then
  `ubfiz` 389 in 207, `ubfx` 315 in 170, `lsl` 237 in 167, `bfxil` 201 in 121,
  `sbfiz` 181 in 121, `lsr` 155 in 95, `asr` 71 in 42, `bfi` 69 in 32, `sxth` 52
  in 30, `sbfx` 49 in 35, `sxtb` 43 in 29.

  **How these were counted, because an earlier pass in this document got it
  wrong.** The scan deduplicates by symbol name, which reproduces the report's
  9,325 functions exactly. An earlier pass deduplicated by address instead and
  found 8,268 distinct addresses. Counted the way the report counts functions,
  size above zero, it is 8,264 distinct addresses against 9,325 symbol names, and
  the missing 1,061 are alias symbols, 435 in `libc.so.6` and 626 in
  `libstdc++.so.6`. Dropping them made every per-family count about 11% low, and
  the 8,268 mixed the two sets that sentence was written to separate. That pass also mixed the two units, quoting a
  refused total from one and an opcode split from the other, so the split did not
  sum to the total; the numbers above come from a single run over one function
  set. **All of it is the planner's script over the five `.deb` files whose
  SHA-256 match `scripts/corpus.lock`, not the repository's tool**, and step 1
  replaces it with a number the repository produces. What it establishes is the
  shape of the population: the family is dominated by the sign and zero extension
  aliases and by field extract and insert, `BFM` is a tenth of it, and `sxtw`
  alone is 39% of the refused words.

  **Two counts of the same population, and why they differ.** A linear scan finds
  1,167 functions carrying at least one refused family word somewhere in the
  symbol's byte range. The report's `affected` figure for the same cause is 730,
  and they are not the same measurement: `word_causes`
  (`real_coverage.rs:543`) judges each word through the translator inside a
  two-instruction body, and the report walks only the instructions the translator
  would reach, so a refused word in dead code is not a blocker (docs/COVERAGE.md
  says so in its own words), while this scan walks every four-byte word in the
  range, including padding and jump tables that sit in `.text`. The 437-function
  difference is therefore dead code and non-code bytes in some proportion **I did
  not measure**: treat that reconciliation as an explanation, not a result.

  **None of this produces the 389.** The pass number is the report's classifier
  count at `5474966`, taken from `docs/COVERAGE.md`, and nothing in this
  document's word counts changes it. The counts are context for what the family
  contains; the 389 is what the report says is blocked on it and nothing else.
- **`crates/translation-core/src/arm64.rs:1729`, `decode_logical_immediate(n,
  immr, imms, datasize) -> Option<u64>`** is the ARM `DecodeBitMasks` expansion
  the project already has, for the *immediate* variant, returning only the
  `wmask`. It cannot express the bitfield form: that needs `immediate = false`
  and both masks, `wmask` and `tmask`.
- **`crates/translation-core/src/translator.rs:181-255`, `is_supported`** lists
  `Lsl`, `Lsr`, `Asr` (the immediate forms) and no general bitfield variant, so a
  word the decoder does not produce cannot reach the translator at all. The
  invariant the suite enforces (`tests/differential.rs:1619`,
  `every_fixture_is_translated`) is that every instruction the decoder produces
  lowers.
- **`crates/translation-core/src/interpreter.rs`** has `shift_value` and
  `shift_value32` and handles the three alias variants; it has no bitfield case,
  because it never receives one. It is the oracle for the translator
  (`CONTRIBUTING.md`, rule 1), so it must gain the family first.
- **`crates/proxy-bridge/examples/real_coverage.rs:626-637`, `decoder_cause`** and
  `classify`/`form_immediate` (`:649`, `:675`) produce the row
  `decoder refuses: data processing immediate / bitfield` from bit tests on the
  word. The row cannot be split by opcode or width today, and `blocker-report.json`
  carries one example symbol per cause and no per-function identity
  (`:997-1030`), so the 389 sole-cause functions cannot be listed as a set.
- **`docs/COVERAGE.md`** records the measurement, and the figures in this bullet
  are the pre-instrument ones at `0a46ada`: 1,291 of 9,325 functions lower
  (13.8%); the bitfield row is 389 sole, 730 affected; greedy step 4 adds 576 to
  reach 6,830 (73.2%), the base withdrawn above. At `2a7d8c7` the same file
  records 1,292 of 9,325 (13.9%), a bitfield row of 345 sole and 952 affected,
  and step 4 at +576 to 6,390. Its own caveat stands: this counts functions that
  translate, not functions that run.

## Scope

**May change:** `crates/translation-core/src/arm64.rs` (decoding the family and
the reserved-encoding refusals), `interpreter.rs` (the family, first),
`translator.rs` (lowering and `is_supported`), `tests/differential.rs` and its
fixture list, `tests/randomized_oracle.rs` (the generator's form table),
`crates/proxy-bridge/examples/real_coverage.rs` (the cause name, so the row
splits, and the per-function record if M3 has not added it),
`scripts/coverage-baseline.txt` if the committed coverage fixture changes,
`docs/COVERAGE.md`, `docs/ROADMAP.md` (one row), and a line in
`docs/NATIVE_BRIDGE_CONTRACT.md` because the supported subset is part of the
contract's limits (`CONTRIBUTING.md`, rule 4).

**May not change, and why:**

- `crates/proxy-bridge/src/elf.rs` and the loader. Relocations and binding are
  M1 and M2; this milestone does not load anything.
- `docs/CALLS.md` and the call path. M3 is in flight; the writer holds that file.
  If M3 lands `TranslationRequest` with a code map, this milestone's lowering
  must not touch it.
- The fault stubs and the fault codes (`translator.rs:78`, `:1917`). Issue #90 is
  open on the invalid-branch stub falling through into the step-budget stub, and
  its fix belongs to that issue. This milestone adds no fault code and does not
  reorder the stubs.
- `scripts/corpus.lock`. The pass number is defined on those five packages; a
  change to the lock changes the denominator and invalidates the comparison.
- `scripts/blocker-report.py`'s download and verification path, and the
  definition of "translates" in `docs/COVERAGE.md`. Same reason.
- The pass criteria of M1 through M7. This milestone adds a row; it does not
  reinterpret anyone else's criterion.
- `TRANSLATOR_CACHE_VERSION` is **bumped**, not exempted: the emitted x86_64
  changes (`CONTRIBUTING.md`, rule 6).

## Step 0: the foundation still works

Nothing is built on a broken base. Each check names the command; if one fails,
stop and report it rather than adjusting the milestone.

1. `cargo test --workspace --locked` green at the branch point, run rather than
   inferred from CI. **If it fails, the milestone does not start**: a red base
   makes every later number unattributable.
2. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked
   -- -D warnings` and `cargo bench --workspace --no-run --locked` green. If any
   fails, fix it in its own commit before the first change here.
3. `python3 scripts/blocker-report.py` reproduces the pre-instrument cause table
   recorded at `0a46ada`: 1,291 of 9,325, and the bitfield row at 389 sole / 730
   affected. The greedy sequence beside that table needs
   `crates/proxy-bridge/examples/real_coverage.rs`, which prints it with a running
   share at every step from `0a46ada` onward. The counts this milestone restates
   were measured at `5474966`, where that example carries no greedy code and
   `scripts/` holds no `blocker-report.py`, so the base the old sequence stands on
   was produced after the commit the counts come from. **If the numbers moved
   because M3 landed, that is expected**: record the new table as the base, and
   record the difference as a finding, not as a new criterion. **If they moved
   with no merge to explain it, stop**: the corpus or the tool is not
   reproducible, and no number measured afterwards can be trusted.
4. The bitfield row's sole set is listed by function: library, symbol, offset,
   cause set. This needs the per-function record that `docs/CALLS.md` step 3 adds
   for M3. **If it is not on `main` at the branch point**, step 1 of this
   milestone adds it, in the same schema, as its own commit. That is the only
   overlap with M3's file, and it is additive.
5. The refusal is confirmed rather than assumed: a one-instruction body holding
   `sxtw x0, w0` is refused today with
   `unsupported ARM64 instruction 0x…`, and that refusal is recorded as the
   before state. If it is not refused, the tree is not what this document
   describes and the document is wrong.

## The contract, written before any code

These are the rules that replace assumptions. Each one is a decision with a
reason, not a restatement of the plan.

1. **One decoded form for the family.** A new
   `Arm64Instruction::Bitfield { opc, rd, rn, immr, imms, sf }` carries the
   encoding, and the aliases (`SXTB`, `SXTW`, `UBFX`, `LSL` immediate, and the
   rest) are names for a decoded form, not separate variants. Reason: the twelve
   aliases are five encodings with different fields, and implementing them
   separately is how a decoder table and its test end up derived from the same
   misreading — the defect class `CONTRIBUTING.md` names four times.
2. **The three existing alias variants are folded in afterwards, in a second
   pull request.** `Lsl`, `Lsr` and `Asr` (immediate) keep working through this
   milestone; once the general path has its own fixtures green, a separate
   change deletes them and routes their words through `Bitfield`.
   Reason: `CONTRIBUTING.md` asks for one concern per pull request, and "decode
   one encoding once" is one concern while "delete three variants" is another.
   Until that second pull request lands, the tree has two paths for one encoding
   and the differential suite must exercise both.
3. **`DecodeBitMasks` is written once.** `decode_logical_immediate` becomes a
   caller of a shared `decode_bit_masks(n, imms, immr, immediate, datasize) ->
   Option<(wmask, tmask)>`; the logical-immediate path keeps using `wmask` and
   keeps its current validation. Reason: the masks are the same expansion, and a
   second copy of it is a second thing to get wrong. Proof obligation: the
   existing logical-immediate tests must pass unchanged, and they are the
   evidence that the refactor changed nothing.
4. **Reserved encodings are refused by a stated predicate, not by a guess.** The
   predicate comes from the ARM ARM pseudocode for `SBFM`/`UBFM`/`BFM`; it is not
   in this repository today and this document does not invent it. The shape is
   fixed: for `sf == 0` the encoding requires `N == 0` and `immr`/`imms` inside
   32 bits; for `sf == 1` it requires `N == 1`; anything else is
   `UnsupportedInstruction` naming the word and the offset. Proof obligation: a
   table of refused words in the pull request, each disassembled by `llvm-mc`
   rather than read by eye (`CONTRIBUTING.md`, "Encoding fixtures"), and one test
   per refused class.
5. **The family does not touch NZCV.** No `SBFM`, `UBFM` or `BFM` sets a flag,
   and the lowering must not read or write the frame's `NZCV` byte. Reason: the
   translator materializes flags lazily in several paths
   (`materialize_nzcv`, `materialize_nzcv_add`), and an instruction that
   silently reloaded them would change a flag value a later `B.cond` reads. The
   differential fixture asserts NZCV is unchanged across each new form.
6. **A 32-bit form writes a zero-extended 64-bit register.** The guest register
   file is 64 bits wide and every other 32-bit form already behaves this way
   (`shift_value32`). The bitfield 32-bit forms must do the same, and the fixture
   asserts the high half is zero.
7. **The interpreter implements it first, and the differential suite is the
   gate.** A form that the interpreter does not implement is not admitted to the
   translator (`CONTRIBUTING.md`, rule 1). The fixture list gains a case per
   opcode and width, with deterministic non-zero inputs and an independently
   computed expected value, because an equality assertion over zeros passes when
   the path does nothing.
8. **The randomized oracle generates the family.** The generator's form table
   (`tests/randomized_oracle.rs`) gains the three opcodes in both widths with
   random `immr`/`imms`, so arbitrary field positions are adjudicated by the
   interpreter, the translator and `qemu-aarch64` rather than by the fixture
   author's choice of constants. Reason: a hand-written fixture covers the shapes
   someone thought of; the corpus's 2,909 refused words are mostly not those
   shapes.
9. **The cause name carries the opcode and the width**, so the report's row
   splits into six rows (`SBFM`/`UBFM`/`BFM` × 32/64) and the milestone's own
   progress is visible before the total moves. Reason: a row that cannot be split
   cannot show which third of the family is still missing.
10. **The cache version is bumped in the commit that changes lowering.** Not a
    separate commit, not later (`CONTRIBUTING.md`, rule 6): a block cached under
    the old lowering keeps answering with the old result, and the symptom is "I
    fixed it and the number did not move".

## Steps, each with a measure

| # | work | measure | produced by |
| --- | --- | --- | --- |
| 1 | split the row by opcode and width; add the per-function record if M3 has not | six rows summing to the current row's sole and affected counts, and a JSON array with one record per blocked function | `python3 scripts/blocker-report.py`, `blocker-report.json` |
| 2 | write the reserved-encoding predicate down from the ARM ARM, and the refused-word table | a table of refused encodings, each disassembled by `llvm-mc`; one unit test per refused class | `make fixtures-check` **runs in CI** — the `Encoding oracle` job (`.github/workflows/encodings.yml`) installs LLVM 18, pinned by the `ubuntu-24.04` runner image and by an assertion on the major version, and runs `scripts/check-encodings.py` unchanged; it also runs locally on any machine with `llvm-mc` 15 or newer |
| 3 | decode the family in `arm64.rs`; keep every reserved encoding refused | decode tests per opcode and width, and the corpus's refused-word count falling as the decoder accepts them | `cargo test -p translation-core`, and step 1's rows |
| 4 | interpreter first: all three opcodes, both widths, all aliases | fixture cases per form with non-zero inputs and independently computed expected values; NZCV and the high half of 32-bit results asserted | `cargo test -p translation-core --test differential` |
| 5 | lowering: shifts and masks from the existing encoder primitives | `every_fixture_is_translated` green with the new fixtures; `backends_agree_on_every_fixture_case` comparing return value, all 31 registers, `SP`, `NZCV` and memory; `TRANSLATOR_CACHE_VERSION` bumped | the same test target |
| 6 | the randomized oracle generates the family | every sequence agrees across interpreter and translator, and the qemu pass agrees with both, with the case count printed | `cargo test --test randomized_oracle` and `make oracle-check`. **`make oracle-check` needs `clang`, `lld`, `binutils-aarch64-linux-gnu` and `qemu-user-static`**, which the agents' sandboxes do not have; it runs in the differential CI job or on a host that does |
| 7 | fold `Lsl`/`Lsr`/`Asr` into the general form (second pull request) | the differential suite unchanged and green; the corpus count identical to the number step 5 produced | `cargo test --workspace` and the report |
| 8 | re-measure the corpus and record it | a new table in `docs/COVERAGE.md` with the same five digests from `scripts/corpus.lock`, the commit and the date; the bitfield row absent; the total at or above the step-0 base plus 389; the per-function set difference against the step-0 base empty on the losing side | `python3 scripts/blocker-report.py`. **This needs network and a Rust toolchain.** Neither agent sandbox has `cargo`; the run happens in CI or on the owner's Codespace, and the pull request says which |
| 9 | update the scoreboard | issue #87's coverage row carries the new table, the commit and the date, and its milestone row for M3b names the evidence | the issue |

Two of these measures cannot be produced by the repository's own tooling in CI,
and the table says so rather than inventing one: the `llvm-mc` round-trip, and
the corpus measurement. Both are still produced by a command in the repository;
what they lack is a machine in CI that can run it.

## Output

- The six-row cause table, before and after, on the same pinned corpus.
- `docs/COVERAGE.md` updated in place: new totals, the bitfield row gone, the
  re-ranked list of what is left, and the same digests as the numbers it
  replaces.
- `blocker-report.json` with per-function identity, so the next milestone's set
  can be listed rather than counted.
- New fixtures in the differential suite and the randomized oracle, and one row
  in `docs/ROADMAP.md` for M3b with its pass criterion.
- One line in `docs/NATIVE_BRIDGE_CONTRACT.md` recording that the supported
  subset now includes the family, and which encodings of it are refused.

## Done when

The answer, not only the tooling.

**The pass number, fixed now: at least 345 of the corpus's functions newly
translate, function by function, and the bitfield row's sole count is zero.**
(Restated from 389 on 26 December 2026 when the coverage instrument changed; the
current number and the decision that restated it are in `docs/ROADMAP.md`'s M3b
section. The arithmetic below is the old measurement's, kept because it is the one
this specification was written against.)

The arithmetic, so it can be checked rather than trusted:

- 389 is the row's sole count in the pre-instrument table at `5474966`, and 345 is
  the same row at `2a7d8c7`; 345 is the pass number this page sets. A sole cause
  is the only thing blocking that function, so implementing the family must lower
  every function in that set. 389 of 9,325 is **4.17%** of the corpus, so against
  the old count the share must rise by at least 4.1 points.
- 576 is the greedy step-4 figure in both runs, and it is larger than either sole
  count because it also counts functions that carry a bitfield word **and** a call
  cause: those unblock only when the call cause is also fixed. It is added to
  5,814 at `2a7d8c7` and reaches 6,390 of 9,325 (68.5%), which is the figure
  `docs/COVERAGE.md` prints at that commit; the 6,254 + 576 = 6,830 of the
  pre-instrument run is withdrawn with the base it stands on.
- **The sole count does not depend on M3's result; 576 does.** That is why the
  floor is the sole count and not something between.
- **What this page does not claim.** The figures are the record at `2a7d8c7` from
  the run recorded at `65e426d`, which ran the tree at `defba0a`; the reason the two instruments differ from their
  first step is not established by that record, and this specification names no
  cause for it.

What each outcome means:

- **Below 389: does not pass.** The analysis or the implementation is wrong.
  Publish the number, use the six-row table to name which sub-family is missing,
  and say which of the two it was. The corpus, the function count and the
  definition of "translates" are not adjusted afterwards.
- **389 to 575: passes.** The shortfall against 576 must be reconciled
  arithmetically against M3's measured landing point: if M3 landed below its own
  67.1% prediction, part of the 187 multi-cause functions were never available.
  Whatever the reconciliation does not explain is a finding about the ranking and
  is reported as one.
- **576 or more: passes**, and it is a finding in the other direction: the
  ranking understated the family, because some functions counted as blocked on
  something else were blocked on a bitfield word. It is not a reason to raise the
  number for this milestone.
- **Any function that translated at the step-0 base and does not translate
  after: fails, whatever the total.** The comparison is the per-function set, not
  the count.

And, all of these together:

1. Every form the engine accepts agrees with the interpreter on the return value,
   all 31 registers, `SP`, `NZCV` and the final memory image, in the differential
   suite.
2. Every generated sequence containing the family agrees with the interpreter and
   with `qemu-aarch64`, on the same state.
3. A reserved encoding is refused by name, with a test per refused class, and
   nothing in the family is silently mislowered.
4. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -D
   warnings`, `cargo test --workspace` and `cargo bench --no-run` pass;
   `TRANSLATOR_CACHE_VERSION` is bumped; `docs/NATIVE_BRIDGE_CONTRACT.md` has its
   line.
5. The pull request states which numbers were measured, on which corpus, at which
   commit, and which of them are predictions that did not come true.

## Limits, stated next to the claims

- **Translating is not running.** The 389 functions still need relocations,
  symbol binding, a call path, a syscall surface and TLS before they execute
  anything, and this milestone supplies none of them. The number it moves is the
  coverage number, not the M7 number.
- **The differential fixtures sample the family; they do not cover it.** They
  cover one case per opcode and width plus the aliases a reader would name. What
  stands behind arbitrary `immr`/`imms` is the shared `DecodeBitMasks` and the
  randomized oracle, and neither proves the masks for every field position —
  they raise the chance of catching a wrong one.
- **The `llvm-mc` check is local.** CI does not install `llvm-mc`, so a wrong
  fixture encoding can pass CI and only be caught by whoever runs `make
  fixtures-check`. That is the state of the repository today, not a choice this
  milestone makes.
- **The corpus measurement is not run by the agents.** With `cargo` absent from
  both sandboxes, the number comes from CI or from the owner's Codespace. A
  number produced there is a real measurement; a number reasoned about is not,
  and this document contains none.
- **The population estimate in "what exists today" is the planner's, not the
  repository's.** Its function filter differs from the report's, so its counts are
  indicative; step 1 replaces it.
- **Refusing a reserved encoding is not the same as proving the predicate.** If
  the ARM ARM's condition differs from what the implementation encodes, the
  engine refuses a valid word or accepts an invalid one, and the test will agree
  with the code because both come from the same reading. The `llvm-mc` table is
  the only independent check, and it is local.
- **This milestone does not touch `SVC`.** Functions whose only remaining
  blocker is a system call stay blocked, which is why the share it reaches is
  bounded well below the corpus.
