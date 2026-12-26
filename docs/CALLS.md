# Inter-function calls (M3): specification

## Goal

One question, answered with data: **once a call may leave the function body, what
share of the functions the blocker report finds blocked on a call actually
lowers, and does a call reach the address it should?**

The report already sizes the gap: `BL` to another function is the sole cause for
2,193 of 9,325 functions in the corpus, a branch leaving the function for 1,206
more, and `BR`/`BLR` for 291. Together they are greedy steps 1 to 3, which take
the corpus from 13.8% to 67.1% of functions. This milestone turns that prediction
into a measurement.

## What exists today, and what each part cannot do

- `crates/translation-core/src/translator.rs`, `discover_basic_blocks` and
  `resolve_branch_target`: every branch, `BL` included, must land inside the body
  being translated. A target outside is `InvalidBranchTarget`. This is why a
  function that calls anything is refused, and it is the whole of the 2,193.
- `crates/translation-core/src/interpreter.rs`: `BranchLink` writes `LR` and
  validates the target against the instruction count of the single function it
  was handed. It carries the same one-function assumption, so it cannot be the
  oracle for a call until it carries the same contract.
- `crates/translation-core/src/arm64.rs`: `BR` and `BLR` are not decoded at all.
  An indirect call is a decoder refusal today, not a target problem, which is why
  it needs its own step and why it shows up in the report as a decoder row.
- `crates/proxy-bridge/src/elf.rs`: the loader applies relocations (M1) and can
  answer `symbol` and `code_for` for one symbol at a time. There is no map from an
  address to the code that lives there, which is what a call needs.
- `crates/proxy-bridge/src/abi_bridge.rs`: `create_translated_trampoline` wraps
  one translated block for a host call. There is no path from a block back into
  another block, so a translated function today cannot call a translated
  function.
- `crates/translation-core/tests/differential.rs` and `scripts/oracle-harness.py`:
  every fixture is one body with one entry and one `ret`, checked against the
  interpreter and then against `qemu-aarch64-static`. There is no fixture where a
  callee is entered, so there is nothing today that would catch a call landing on
  the wrong address.

## Scope

May change: `translator.rs`, `interpreter.rs`, `backend.rs` (the contract types),
`arm64.rs` (decoding `BR`/`BLR`), `crates/proxy-bridge` (address resolution and
the call path), `tests/differential.rs` and a new call fixture,
`scripts/oracle-harness.py` (a two-body case), `docs/`.

May not change: `elf.rs` relocation semantics (M1, landed and measured), the
syscall surface (M4), thread-local storage (M5), register allocation (M6), the
crate version. `TRANSLATOR_CACHE_VERSION` is bumped, because lowering changes.
The `is_supported` refusal list stays exhaustive: a word the decoder refuses is
still a generator bug, and every new acceptance is added to the list of what is
supported rather than the list of what is not.

## Step 0: the foundation still works

Nothing is built on top of a broken base:

1. `cargo test --workspace --locked` green at the branch point.
2. The blocker report reproduces its recorded numbers:
   `python3 scripts/blocker-report.py --library libc6` gives 237 of 2,683.
3. The one-function path still translates: the existing differential fixtures
   pass unchanged, and a single-body function with no call still lowers.
4. The refusal is confirmed rather than assumed: a two-function object where the
   first calls the second is refused today with `invalid ARM64 branch target`,
   and that refusal is recorded as the before number for step 2.

If any of the four fails, stop and report it rather than adjusting the milestone.

## The call contract

This is the part that has to be written down before any of it is built, because
it replaces a contract the whole engine currently assumes.

1. **A body is entered at an address.** Translation takes a code map (address to
   bytes, one entry per loaded object) instead of only a byte slice. A block is
   identified by its start address.
2. **A direct call inside the image, outside the body,** lowers to a call into
   the block for that address, translated on demand and cached by address.
   `LR` receives the address of the following instruction, as the architecture
   says.
3. **A call outside the loaded image is refused by name**, never executed:
   `CallTargetOutsideImage { target }` when the address is known to be outside
   every mapped region at translation time, and a runtime refusal naming the
   address when it is only known then. Refusal is a value the caller can act on,
   not a panic and not a jump.
4. **An indirect call is resolved through the code map.** `BR`/`BLR` read the
   register, and the resulting address must resolve. What a PLT stub does on
   AArch64 is `adrp`/`add`, `ldr` from the GOT, `br`; the loader already wrote
   the GOT entry (M1 applies `GLOB_DAT` and `JUMP_SLOT`), so the loaded address
   is the bound one. A GOT slot that is still zero is refused by name:
   `UnresolvedCallTarget { slot }`. Lazy binding through `_dl_runtime_resolve`
   is out of scope and is refused, not emulated.
5. **Recursion is allowed and bounded.** A call to a block already on the stack
   is not special-cased; it terminates through the same instruction budget and
   native stack guard the engine already has. The budget is a property of the
   call, not of the body.
6. **Tail calls are resolved by the same mechanism.** A `B` whose target is
   outside the body enters the target block without writing `LR`. They are in
   scope because the report shows 1,206 functions blocked on them and because
   leaving them out would leave the second-largest cause untouched while the
   machinery for it is already there.
7. **The cache key includes the code map.** A block lowered for one image is not
   valid for another; the persistent cache key gains the image digest it was
   lowered against.
8. **The interpreter carries the same contract**, so that it remains the oracle
   for the translator rather than a second, differently-behaved model.

## Steps, each with something measurable

| step | work | measure |
| --- | --- | --- |
| 1 | decode `BR` and `BLR`; keep them refused by the translator until step 3 | the `BR`/`BLR` row leaves the decoder bucket and appears as a translator row; distinct words added, cache version bumped |
| 2 | code map, on-demand translation, direct call lowering, refusal for a target outside the image | corpus functions lowered, before and after, on the five-library corpus |
| 3 | indirect call through a resolved GOT slot; refusal for an unresolved one | the 291 `BR`/`BLR` sole-cause functions, before and after |
| 4 | interpreter parity for all of the above | the differential suite's existing fixtures still pass; the new two-body fixture passes against both backends |
| 5 | the qemu check: a callee reached directly and through a GOT slot | `scripts/oracle-harness.py` passes on the new fixture, with the same final state on both sides |
| 6 | re-measure and record | `docs/COVERAGE.md` updated with the new table, date, commit and the same corpus hashes |

## Output

- A before/after table: each call cause, functions lowering before, functions
  lowering after, and the running share of the corpus.
- `docs/COVERAGE.md` updated in place, with the new ranking showing what is left.
- Machine-readable: the same `blocker-report.json` the existing command already
  writes, run on the same pinned corpus, plus the differential fixture record for
  the two-body case. No new report format.

## Done when

The answer, not only the tooling:

1. **The share is measured against a number fixed before the work starts:
   at least 50.0% of the corpus, 4,663 of 9,325 functions, must lower.** That is
   the pass condition, and it is chosen now rather than after the measurement.
   The report predicts 3,690 functions whose only blocker is a call; added to the
   1,291 already lowering that is 4,981, or 53.4%. The pass number sits below the
   prediction on purpose, so that a small shortfall is a result rather than a
   failure.
   - Landing between 50.0% and 53.4% passes, and the shortfall is recorded as a
     finding about the analysis.
   - Landing above 53.4% also passes, and is a finding about the analysis in the
     other direction: it means some functions the report counted as blocked on
     something else were in fact blocked on a call, so the ranking in
     `docs/COVERAGE.md` is wrong in a way worth correcting before the next
     milestone is chosen. It is not a reason to raise the pass number for this
     milestone.
   - Landing below 50.0% does not pass. That is a legitimate outcome of a
     measurement: it means the analysis or the implementation is wrong, not that
     the corpus was unlucky. The response is to publish the number, diagnose
     which of the two it was, and say so in the PR, never to adjust the corpus,
     the criterion or the corpus's function count after the fact.
   - The greedy figure of 67.1% is a projection over steps that come after this
     milestone - bitfields, conditional select, SIMD. It is not part of this pass
     condition and is not a target; it appears only to show what the later steps
     are worth.
2. **At least one function reaches an imported symbol through a PLT stub and
   returns the right value under `qemu-aarch64-static`**, with the callee entered
   both directly and through the resolved GOT slot.
3. A call to an address outside the loaded image is refused by name, with a test
   per refusal variant.
4. A self-call terminates through the budget rather than the host, with a test
   that bounds it externally so a regression fails instead of hanging.
5. `fmt`, `clippy --workspace --all-targets -D warnings`, `cargo test --workspace`
   pass, `TRANSLATOR_CACHE_VERSION` is bumped, and the refusal list is still
   exhaustive.
6. A PR states which numbers were measured, on which corpus, at which commit, and
   which of them are predictions that did not come true.

## Limits, stated next to the claims

- **A call that returns does not mean the callee is correct.** The differential
  fixture checks one callee against the interpreter and qemu. The corpus number
  says functions lower; it does not say they compute the right thing, and it does
  not say they run: imports, TLS and the syscall surface can still stop a
  function at run time.
- **Recursion is bounded, not proven.** A recursive fixture must terminate and
  agree with the interpreter; nothing here claims anything about deep recursion,
  stack growth, or a callee that never returns.
- **Tail calls are resolved, not re-verified.** A `B` outside the body enters the
  target block; that the target's own behaviour is right is the callee's problem,
  the same way a `BL` is.
- **Lazy PLT binding is out of scope.** Only GOT entries the loader has already
  written are followed; a zero slot is refused by name.
- **This is not an ABI implementation.** The call contract covers moving control
  to the right address with the right `LR`. Argument passing beyond the subset the
  engine already handles, variadic conventions, and calls into a second object
  that has not been loaded are separate questions this milestone does not answer.
