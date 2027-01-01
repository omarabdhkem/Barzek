# Slice: the run-share harness, completed — control library, oracle half, corpus share

**What this closes.** `docs/RELEASE_BOUNDARY.md` row 8, M6b: the beta's own instrument. It is the last beta row whose work is a tool rather than engine semantics, and every other open row - M3, M3b, M4, M5 - is measured in functions that run end to end, which is the number this slice makes real. Until it exists, "how far is the beta" is answered by reading code.

**What is already true, and what is missing.** `crates/proxy-bridge/examples/run_share.rs` (since `0729242`, extended since) enters every function the manifest names at a set of depths with one fixed input set, and it already has both halves: `--oracle <script>` compares each function with `qemu-aarch64`, separates `mismatched` from `not_addressable` from `missing`, and - the part that matters most - **refuses to measure at all when the oracle does not answer a known function**, with the reason written out: "a missing oracle and an agreeing corpus look the same in the output". Its header still describes the engine half only, which is why this page's first draft repeated that; the code is ahead of its own comment.

So the three things missing are narrower than a first reading suggests: **the control library**, **a corpus-level report that enforces the two failure conditions and publishes the table with the corpus identity**, and **the job that runs it where the work lands**. All three are `scripts/`, `.github/` and fixtures - no engine change, and nothing under `crates/`.

**The acceptance criteria are written before the code.** Each row is a sentence a reviewer can check by running something. A row that would pass with the harness unable to tell "returned" from "returned the right answer" is not in this list.

| # | what has to be true | decided by |
| --- | --- | --- |
| 1 | **the control library exists and the build asserts its own property**: one C source exporting `control_sum_six`, `control_nested_call`, `control_memory_copy`, `control_bit_branches`, `control_condition_matrix`; built `-nostdlib -shared` for aarch64; the object committed beside its source, its README and its SHA-256 | `scripts/control-lib/build-control-lib.sh` fails if `readelf -d` shows any `DT_NEEDED`, if any relocation is a TLS model, or if any relocation type is outside `RELATIVE`, `ABS64`, `GLOB_DAT` and `JUMP_SLOT`. A reviewer without an aarch64 toolchain can check it by running the script, which is the point |
| 2 | **the control passes through the same path the corpus does** - loaded as an object, resolved by name from `.dynsym`, entered, and compared with `qemu-aarch64` on the return value and the memory the function wrote | the harness reports all five as entered and matched. **A harness that reports zero on the control fails, whatever it says about the corpus** - the run exits non-zero |
| 3 | **the three oracle outcomes stay separate all the way to the published table**: returned and matched, returned and differed, returned and not compared | the report prints those three counts per library and for the corpus, and no arithmetic anywhere in it adds the third into the first. The tool already refuses to measure when the oracle is absent; the report must carry that refusal through as a **non-zero exit with the tool's own reason**, not a blank cell |
| 4 | **the corpus share is published, per library and for the corpus**, with functions attempted, entered from outside the object, returned and matched, lowered but never entered with each one's reason, and the share that ran end to end | one run over the five objects pinned in `scripts/corpus.lock` prints the table with the five `.deb` digests, the input-set hash and the commit it was measured at |
| 5 | **the share cannot exceed what translates.** A reported share above the same commit's translate share is a harness bug | the report **reads the census's figure out of `docs/COVERAGE.md` at the head it is running on** rather than carrying a constant, and exits non-zero with both numbers and the line it read when the share is the larger. A warning is not enough: a number that contradicts the census has to stop the run |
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

1. **the control library** - `scripts/control-lib/control.c`, `scripts/control-lib/build-control-lib.sh` with its four assertions, the built `.so` and its digest beside them, and a README that says why a control is a loaded object and not five bodies. Criteria 1 and 2.
2. **the corpus report** - `scripts/run-share-corpus.py`: runs the harness with `--oracle` per library, parses its buckets, prints the table with the five digests, the input-set hash and the commit, and enforces the two failure conditions. Criteria 3, 4, 5 and 6.
3. **the job** - CI runs the control and the corpus report at the head and writes the table into the step summary. Criterion 7.
4. **the record** - the first honest number, in the page that owns it, with what it means: a share of functions that **run** is not a share of functions that **work**, and the difference is where a reader draws the wrong conclusion.

**Who writes what, as the director set it:** the harness's engine half and its oracle half already exist under `crates/`, and `crates/` stays the writer's. This slice's work is `scripts/`, `.github/` and docs, and I write it. The one thing I cannot do here is build the control object: this environment has no clang with an aarch64 target, no lld and no `qemu-aarch64-static`, so the `.so` is built by whoever has the toolchain (the delivery agent does, and built a clang aarch64 object for #272), and the build script is what makes the object checkable by someone who only has the file.

## Criterion 1 was run, in the end

An earlier version of this section said criterion 1 - "the control library builds and its build asserts its own property" - could not be satisfied in the environment where this page was written. That was true of the first attempt and it is not true now, so it is struck by writing what happened instead.

The environment had no `clang`, no `ld.lld` and no `qemu-aarch64-static` in `PATH`, and no writable apt list. The toolchain is still installable without root, and it was installed and used. The recipe, from the delivery agent that built a clang aarch64 object for #272: download `clang-18`, `lld-18`, `libllvm18` and `libclang-cpp18` for jammy from `apt.llvm.org`, extract each with `dpkg -x` into one tree, put that tree's `/usr/lib/x86_64-linux-gnu` and `/usr/lib/llvm-18/lib` on `LD_LIBRARY_PATH`, and use the `clang` and `ld.lld` inside it. `libllvm18` is not optional: without it clang dies with a shared-library error that reads like every test being refused rather than like a broken toolchain.

`scripts/control-lib/build-control-lib.sh` then built `control.so` - the committed object is 2,584 bytes, SHA-256 `577e2f81c4a883a6ea95e4c328157f7cdfc4573c66cc35b6fb827f48b3a11468` - and all four assertions passed: no `DT_NEEDED`, no TLS relocation, no relocation type outside `RELATIVE`, `ABS64`, `GLOB_DAT` and `JUMP_SLOT` (the object has no relocations at all, which is the stronger result), and all five exports present.

That object was 2,928 bytes, SHA-256 `c4cd4fc624a9f2e24d421a7f53f903a16ba6fde186957e07e0e66795390d66b6`, when this page was first written at 09:51 - historical figures, and marked so. `947e6ce` rebuilt it without vectorised bodies at 13:44 the same day, which made it 2,584 bytes and `577e2f81`, and this page went on saying the old numbers until `scripts/check-artifact-figures.py` started comparing the prose against the object and its sidecar. Nothing did anything wrong in that story: the rebuild commit had no reason to read this page, and nothing told it to. A commit that changes an artifact and a page that describes it are two files with no link between them, and the link has to be a check or it does not exist.

So criterion 1 is met by a run, on this branch, at the commit that added the object, and not by the existence of a script. What remains unverified is criterion 1 on a CI head - the job in commit 3 has not run - and everything that needs `qemu-aarch64`, which is still absent here.

The control library lives under `scripts/control-lib/` rather than at the roadmap's old path, because the control is a tool that a script builds and a job runs, and `crates/` is the engine. The roadmap line moved with it in the same change.

## What makes this slice fail rather than ship

- **If the control library needs a relocation the engine cannot apply**, it inherits the blocker it exists to detect, and the fix is the control's shape rather than the engine's: it is built `-nostdlib -shared` with relative relocations only, and the build script is what keeps that true.
- **If `qemu-aarch64` cannot run in the job**, the corpus run says so on its own line and prints no share. A job that goes green because the comparison was skipped is the one outcome this slice must not produce.
- **If the harness's own share exceeds the census's translate share**, the harness is wrong and says so. That is the check that makes the two instruments agree about what "ran" means.
