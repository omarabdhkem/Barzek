# Slice: the run-share harness, completed — control library, oracle half, corpus share

**What this closes.** `docs/RELEASE_BOUNDARY.md` row 8, M6b: the beta's own instrument. It is the last beta row whose work is a tool rather than engine semantics, and every other open row - M3, M3b, M4, M5 - is measured in functions that run end to end, which is the number this slice makes real. Until it exists, "how far is the beta" is answered by reading code.

**What is already true, and what is missing.** `crates/proxy-bridge/examples/run_share.rs` (since `0729242`) enters every function the manifest names at a set of depths, with one fixed input set, and reports what came back per library with the corpus identity, the input-set hash and the commit. Its own header says what it is not: **it does not compare with `qemu-aarch64` yet, so nothing it prints is a correctness share.** The three things missing are the control library, the oracle half, and the corpus-wide aggregation with the two failure conditions the criterion names.

**The acceptance criteria are written before the code.** Each row is a sentence a reviewer can check by running something. A row that would pass with the harness unable to tell "returned" from "returned the right answer" is not in this list.

| # | what has to be true | decided by |
| --- | --- | --- |
| 1 | **the control library exists and the build asserts its own property**: one C source exporting `control_sum_six`, `control_nested_call`, `control_memory_copy`, `control_bit_branches`, `control_condition_matrix`; built `-nostdlib -shared` for aarch64; the object committed beside its source, its README and its SHA-256 | `scripts/build-control-lib.sh` fails if `readelf -d` shows any `DT_NEEDED`, if any relocation is a TLS model, or if any relocation type is outside `RELATIVE`, `ABS64`, `GLOB_DAT` and `JUMP_SLOT`. A reviewer without an aarch64 toolchain can check it by running the script, which is the point |
| 2 | **the control passes through the same path the corpus does** - loaded as an object, resolved by name from `.dynsym`, entered, and compared with `qemu-aarch64` on the return value and the memory the function wrote | the harness reports all five as entered and matched. **A harness that reports zero on the control fails, whatever it says about the corpus** - the run exits non-zero |
| 3 | **the oracle half exists, and its three outcomes are never folded**: returned and matched, returned and differed, returned and not compared | the corpus run prints those three counts separately per library; a function that returned with no oracle case available is counted in the third, not the first. A run with no `qemu-aarch64` available prints no share at all and says so on its own line |
| 4 | **the corpus share is published, per library and for the corpus**, with functions attempted, entered from outside the object, returned and matched, lowered but never entered with each one's reason, and the share that ran end to end | one run over the five objects pinned in `scripts/corpus.lock` prints the table with the five `.deb` digests, the input-set hash and the commit it was measured at |
| 5 | **the share cannot exceed what translates.** A reported share above the same commit's translate share in `docs/COVERAGE.md` is a harness bug | the tool compares its own share against the census's figure for the head and exits non-zero with both numbers when the share is the larger |
| 6 | **the same head and input set produce the same numbers** | two consecutive runs at one head print identical counts; only elapsed time differs |
| 7 | **it runs where the work lands**, not on someone's machine | a CI job runs the control and the corpus share at the head and writes the table, the digests and the commit into the step summary; the job's absence or a red job is visible on the pull request |

**What this does not do, and why it is still worth the slice.** It will publish a small share. M3 is part met, M3b's pass number is not reached, M4 loses 449 of libc's functions at an `svc`, and M5's second half does not exist - so the first honest number this harness prints will be low, and the page that records it must say that it is low for reasons the harness itself lists per function. That is the value: after this slice, each of those four rows has a measured distance instead of a paragraph.

## What it deliberately leaves out

- **M4, the syscall surface.** The largest remaining engine row (449 functions die at an `svc`). It changes the trap path and belongs in its own slice with its own criteria; this one only counts it.
- **M5's second half, `TLSDESC`, and M3's remainder.** Both are engine semantics with their own gates.
- **M3b's pass number.** The bitfield row's 345 is a census claim, and the census is not this tool.
- **Any speed claim.** The harness measures what runs, not how fast. The interpreter is the oracle's peer here, and no timing is published.
- **A threshold on the share.** The criterion says published, not compared with a number fixed in advance, and this slice keeps that: the tool reports, it does not grade.
- **The widened corpus.** `scripts/corpus-2.lock` is not named by the criterion and does not move this gate.

## The refusal-cost property: judged, and it belongs in a later slice

The question is whether a refusal that drags no other body's translation is worth guarding, which needs a `translations` field on the engine's refusal error. **It belongs after this slice, not in it**, for three reasons, in order of weight:

1. **No beta row requires it.** The beta's nine rows are about loading, calling, decoding, syscalls, TLS, ifuncs, the harness and the demonstration. A guard on refusal cost closes none of them, and a slice that grows past its row is the failure mode this project has already paid for.
2. **The evidence to decide it does not exist yet, and this slice produces it.** The harness records translations per attempt; once it runs over the corpus, how often a refusal drags a neighbouring translation is a number rather than a worry. A guard built before the measurement is a guard chosen by intuition, and this project's own rule is that a number decides and a paragraph does not.
3. **It is an engine interface change.** Adding a field to a refusal error touches the engine's public shape, and the writer's own rule from last night applies: an interface change lands with the thing that needs it, not in anticipation of it.

**The shape it takes when it comes**: a later slice that adds `translations` to the refusal error, and a test asserting that a refusal of a body at depth 1 leaves the translation count of its caller unchanged. Until then the number is recorded, not guarded.

## How the work is cut, and who does what

Four commits, in this order, each green on its own:

1. **the control library** - source, build script with its three assertions, committed `.so`, README with the digest, and the harness path that loads it by symbol and compares it with qemu. Criteria 1 and 2.
2. **the oracle half** - the per-function comparison and the three separate counts. Criterion 3.
3. **the corpus report** - the four buckets with reasons, the digests, the input-set hash, the commit, and the two failure conditions. Criteria 4 and 5, and the determinism check in 6.
4. **the job** - CI runs it at the head and publishes the table. Criterion 7.

**This page is the criteria; the engine work is the writer's.** I plan and I check; the commits that touch `crates/` come from the writer, authored as the owner, and merge to the default branch rather than sitting on a branch. This page lands first, so that the first implementation commit has a criterion to be red against.

## What makes this slice fail rather than ship

- **If the control library needs a relocation the engine cannot apply**, it inherits the blocker it exists to detect, and the fix is the control's shape rather than the engine's: it is built `-nostdlib -shared` with relative relocations only, and the build script is what keeps that true.
- **If `qemu-aarch64` cannot run in the job**, the corpus run says so on its own line and prints no share. A job that goes green because the comparison was skipped is the one outcome this slice must not produce.
- **If the harness's own share exceeds the census's translate share**, the harness is wrong and says so. That is the check that makes the two instruments agree about what "ran" means.
