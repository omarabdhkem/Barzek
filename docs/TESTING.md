# Testing and benchmarking

This document describes the verification and measurement environment of the
workspace: what is covered today, how to reproduce it locally, and which
categories remain out of reach until the interface is exercised by a real
runtime rather than a simulated one.

## CI layout

- `.github/workflows/rust-ci.yml` runs on pull requests to `main` and is the
  strict merge gate: `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace --locked`,
  `cargo test --workspace --release --locked`, and `cargo bench --no-run`.
  It also runs the `differential` job
  (`cargo test -p translation-core --test differential --locked`) on every
  pull request.
- `.github/workflows/testing-bench.yml` runs on pushes to `main` that change
  `crates/`, `Cargo.toml`, `Cargo.lock` or the workflow itself, and on manual
  `workflow_dispatch`. It repeats formatting, Clippy, and test checks (with
  `OEM_REQUIRE_CROSS_TOOLCHAIN=1`), then runs `cargo bench --workspace` and
  archives the Criterion output plus the CPU fingerprint as a GitHub Actions
  artifact. It never commits results back to Git.

Running `cargo test --workspace` locally skips the real-fixture tests when clang or
an AArch64 linker is missing, printing `skipping cross-compiled AArch64 fixture
test`. CI sets `OEM_REQUIRE_CROSS_TOOLCHAIN=1` on both the debug and the release
test run, which turns that skip into a failure. The local skip is deliberate, but
it means a missing toolchain passes on a laptop and fails in the one place the
fixture matters, so read the skip line rather than the green summary.

Work lands on `main` through pull requests, and benchmark runs are archived
from `main` the same way every other CI run is.

## Local verification

Run from the workspace root:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench --no-run
```

If a command cannot run, report the exact blocker and the closest validation performed (see the validation gate in [`CONTRIBUTING.md`](../CONTRIBUTING.md)).

### Useful commands

```sh
# Build
make build

# Format check
make fmt

# Lint (warnings denied)
make lint

# Tests
make test

# Bench compile-check
make bench

# Docs build
make doc

# Packaging input/layout check
make package-check
```

To run every benchmark once (a fast smoke test of all workloads):

```sh
cargo bench --workspace -- --quick
```

To produce full Criterion reports locally:

```sh
cargo bench --workspace
```

The HTML report is written to `target/criterion/report/index.html`; the raw
per-benchmark JSON (for example `estimates.json` and `benchmark.json`) is
written under `target/criterion/<group>/<benchmark>/`.

## What is tested today

### `translation-core`

Unit tests in `crates/translation-core/src/`:

- `code_cache`: blobs are stored and looked up by `ElfDigest` (SHA-256 of the
  ELF bytes), backend identity is part of cache selection, corrupted cache
  files are rejected as `CacheError::Corrupt`, and empty payloads are
  rejected.
- `simd_bridge`: full copy including vectorized part and tail, short
  destination detection, the standard CRC-32C check value, and equality of
  the portable and runtime-dispatched (SSE4.2 when available) CRC paths.
- `arm64` / `x86_64` / `backend`: the reference decoder and emitter translate
  the documented subset (`ADD`, `SUB`, `MOV`, `MOVZ`, `RET`), reject
  everything else, and the emitted code is executed in tests.
- `exec_mem`: the W^X transition is observed through `/proc/self/maps`
  (`rw-p` before sealing, `r-xp` after), sealed code executes, and empty
  allocations are rejected.
- Criterion benchmarks (compile-check via `cargo bench --no-run`):
  `translation_bench`.

Integration tests:

- `tests/differential.rs` drives `InterpreterBackend` and `TranslatorBackend`
  over the A64 algorithm fixtures with the same arguments and guest memory
  image, comparing the returned `u64`, final `X0..=X30`, `SP`, `NZCV`, and
  guest memory. Translator rejections must be explicit
  `UnsupportedInstruction` errors naming an instruction in the fixture.
- `tests/jrand48_r_arm64.rs` runs glibc's own `jrand48_r` and the
  `__drand48_iterate` it calls, cut unaltered from the pinned libc, and checks
  the state it leaves against the generator `drand48(3)` specifies. The second
  call is fed the state the first one left, so the carry through the three
  shorts is exercised rather than one step from a constant.
- `tests/differential_arm64.rs` decodes a hand-written oracle table through
  the crate's `arm64::decode` and checks every word against the variant and
  register fields the table names, so a decoder change that stops decoding a
  supported word, or decodes it into a different variant, fails here. It does
  not execute anything; instruction semantics and CPU state are the other
  tests' business.
- `tests/elf_safety_stress.rs` builds well-formed and malformed AArch64 ELF
  fixtures, exercises every cache corruption check, and stress-tests the
  cache from eight concurrent threads.

### What a differential cannot see

A comparison between the two backends catches **divergence**, not **error**.
When the interpreter and the translator are wrong in the same way - one shared
decoder, one shared reading of the architecture, one copied mask - they agree,
and a differential passes.

That is not hypothetical. On 2026-12-30 both backends placed the field of the
unsigned bitfield shift at bit 0 instead of at `datasize - immr`, because both
rotated the mask only for the insert form. They agreed with each other on
`0x048e3896ca17` while the answer was `0x1902d9aeca17`. The mistake was found by
running a real library function and comparing with the generator's own
definition, not by comparing the backends.

So a test carrying an expected value derived from the architecture, from a
specification's definition, or from another implementation is not a supplement
to the differentials. It is the only thing standing between this engine and a
mistake the two paths make together. `tests/bitfield_insert_arm64.rs` states the
rule in its own header: the interpreter is not a reference, the architecture is.

That rule has now paid four times in one week, and it is worth reading as a
pattern rather than as four accidents. Every one of these was written from the
code it was watching, and every one of them held a bug in place:

- the `lsl`/`ubfm` mask test, written from the lowering that rotated the mask
  only for the insert form, so both backends agreed on a wrong answer;
- the `DUP` decode assertion, which called the general form's word the element
  form because the decoder had one arm for both;
- the `DUP` interpreter test, which seeded a *vector* register where the
  instruction reads a general one - the shape of the decoder's mistake rather
  than of the instruction;
- `the_indexed_vector_pair_writes_the_base_back_and_moves_the_elements`, which
  asserted that `stp q0, q0, [x3, #32]` wrote at the base, because the lowering
  dropped the offset in that form. That one was `memcpy`'s tail being cut short
  above 32 bytes, in every program the engine would ever run.

The question to ask of any assertion is where it came from. If the answer is
"the code I just wrote", it is not yet a test of anything.

A regression test for an address bug should read memory, not the round trip:
**a consistently wrong address round-trips perfectly.** The pair's offset form
writes and reads through the same wrong address if the offset is dropped, so the
value comes back and the test passes; asserting the byte at the address the
offset names, and that nothing landed at the base, is what fails.

The same lesson arrives from the other side: **a test can pin a misunderstanding
as firmly as it pins a requirement.** On 2026-12-30 glibc's `strchr` answered
its terminator for every needle, on both backends, because the decoder had one
arm for two forms of `DUP` and read the general form's `Rn` as a vector register.
Two pinned tests were holding that bug in place. One asserted that the word at
`0x264b30` decoded as the element form with `index: 0`; the other seeded a
*vector* register where the instruction reads a general one. Both were written
from the implementation rather than from the manual, and neither would have
failed through any number of correct fixes to the code they were watching. The
question that separates a misunderstanding from a requirement is where the
assertion came from: if the answer is "the code I just wrote", it is not yet a
test of anything.

And a new comparison is not evidence until it has failed on a known-wrong
input. `scripts/strchr-oracle-check.py` was run against the answers the engine
gave *before* the fix - `HAYSTACK+11` for all three needles - and reported all
three as mismatches with exit 1, and only then was it run against the fixed
engine, where it agrees with qemu on the offset as well as the value. A green
comparison whose red has never been seen is a comparison that may be comparing
nothing.

### A differential proves its inputs, and nothing more

Everything above is about a differential that passes on a *wrong* answer. There
is a second way a differential fails to prove anything, and it looks like
success: the answers are right, the comparison is real, and the inputs never
reach the code that is broken.

On 2026-12-30 that was `strchr`. The body compares a whole vector at a time: a
match inside the first aligned sixteen bytes returns from the fast path at
`+0x30`, and a match anywhere later is found by the loop at `+0x50`. The
differential had three cases - a match at the first byte, a match at index 10,
and an absent needle - and all three returned before the loop was entered. The
loop was broken: the decoder read `LD1 {Vt.16B}, [Xn]` as its post-index form and
advanced the base sixteen bytes the encoding never asked it to advance, so every
haystack was scanned from sixteen bytes too far in. The differential passed for
as long as that bug existed, because the assertion was never weak and the inputs
never arrived.

So the way to know what a differential proved is the **body's branches**, not the
fixture's shape. Read the disassembly, list the paths that return, and give each
one an input that reaches it. For `strchr` that is five cases, and the loop is
the second of them:

- a match in the first vector (the fast path returns);
- a match in a later vector (the loop runs);
- a match at the last byte before the terminator;
- the needle absent;
- the empty string.

Each body gets this treatment as it is landed, not as a retrofit at the end.
`strnlen` has the same shape and its three `maxlen` cases may all sit in one
path; that is worth checking rather than assuming.

The same habit has a third failure, and it is about pages rather than tests: **a
page written from a disassembler's mnemonic invents forms the manual does not
have.** Three times now a milestone page has described an architecture that does
not exist - `DUP`'s element and general forms as one arm, the pre- and post-index
pair as one encoding, and "the structure load's offset and register-offset forms"
for a family whose manual has exactly two encodings, "No offset" and
"Post-index", and no immediate-offset form at all. Each sentence was true of the
mnemonic and false of the encoding. The check is the encoding table: the field
layout on the instruction's own Arm page, read before the arm is written, rather
than the name the disassembler prints.

The sharpest form of that failure is a wrong answer that is a legitimate answer.
`strnlen` returns `maxlen` when no terminator appears within it, so a scan that
starts sixteen bytes too far along returns the bound instead of the length - a
value the function is allowed to return, on an input where it is wrong. Nothing
faults, nothing looks odd, and the bug would have shipped as `strnlen` returning
the bound slightly too often. That is why the tests here are shaped the way they
are: an answer is checked against the architecture's definition, not against
whether it looks like something the function could say.

Two lessons from the same week belong to the same rule. **"Both backends
agree" is not evidence** when both were built from one reading - the `DUP`,
`lsl`/`ubfm` and structure-load bugs were all agreed on by the interpreter and
the translator, because the interpreter was written from the same decoder. And
**a test written from the lowering can pin the misreading**: the structure
load's test asserted that the plain form advanced its base, and explained the
advance by calling the form post-indexed, which is not what bit 23 of the word
says. That is the fifth pinned test in this file's list, and it was found the
same way as the other four - by running a real library function against another
implementation rather than against the engine.

### `proxy-bridge`

- Unit tests cover the `NativeBridgeItf` C layout/version contract, the
  Rust mirror of the AOSP struct, thread-local `getError`, idempotent
  `initialize`, rejection of invalid handles, and the exported C ABI callback
  prototype (`oem_bridge_*`).
- `tests/e2e_native_bridge.rs` loads a synthetic ARM64 `.so`, translates its
  `add` function on demand, executes the resulting trampoline, and checks the
  error paths.
- `tests/cross_compiled_aarch64.rs` compiles real C source with
  `clang --target=aarch64-linux-gnu` into an actual AArch64 ELF shared object,
  verifies its ELF identity and exported symbols, then loads, translates, and
  executes `add`, `sub`, `second`, and `identity` through the exported
  `NativeBridgeItf`. It also asserts that `mul` fails cleanly, that
  trampolines are cached, and that the guest image is mapped read/write and
  never executable.
- `tests/art_lifecycle_stress.rs` simulates the ART `libnativebridge`
  lifecycle (`initialize` -> `loadLibrary` -> `getTrampoline` -> `getError`
  -> `unloadLibrary`) across 16 concurrent threads. It checks unique
  handles, stable trampolines per `(handle, symbol)`, thread-local error
  isolation, `r-x` (never writable) trampoline mappings, `rw-` (never
  executable) guest images, and correct execution under contention.

Each trampoline call starts from freshly zeroed guest memory, so a value
stored by one call is not visible to the next, and a round-trip test has to do
its load and its store inside a single call. The guest stack is
`[STACK_TOP - DEFAULT_STACK_SIZE, STACK_TOP)`, with `STACK_TOP = 0x7fff_0000_0000`
and `DEFAULT_STACK_SIZE = 64 * 1024` in
`crates/translation-core/src/memory.rs`, so `STACK_TOP - 8` is the last aligned
word inside the mapping: a test may use it, and a test that steps past it is
measuring its own arithmetic rather than the bridge.

A fixture whose arithmetic is wrong fails the same way a broken bridge does, so
a fixture test asserts a value the body cannot reach by accident, and every word
in a hand-built body is confirmed through
`llvm-mc -triple=aarch64 -show-encoding` before it is used.

### Cross-compiled fixtures

The harness in `crates/proxy-bridge/tests/common/mod.rs` looks for `clang`
and the Rust toolchain's multi-target `rust-lld` (exposed to clang as
`ld.lld`). When either is unavailable, the cross-compiled tests print a skip
message instead of failing. Set `OEM_REQUIRE_CROSS_TOOLCHAIN=1` to turn a skip
into a failure. The `Run tests` step in `.github/workflows/rust-ci.yml` sets
this variable for `cargo test --workspace --locked`; its separate release
step runs `cargo test --workspace --release --locked`.

The fixture is never executed natively: it is a real AArch64 ELF treated as
data by the loader, while only translated x86_64 code runs on the host. No
AArch64 emulator or sysroot is required.

### ThreadSanitizer

The stress tests are plain `cargo test` on stable. For a sanitizer-backed run
on a nightly toolchain:

```sh
RUSTFLAGS="-Zsanitizer=thread" \
  cargo +nightly test -Zbuild-std --target x86_64-unknown-linux-gnu \
  -p proxy-bridge --test art_lifecycle_stress
```

ThreadSanitizer is a nightly-only Rust feature, so it is not part of the
required CI gate.

## Instruments a host turns on

Two rings answer questions a frame dump cannot, and both are fixed arrays on
`GuestMemory` with no allocation.

- **Stack-pointer writes.** On by default. `stack_pointer_history()` returns
  `(guest pc, sp)` for the last thirty-two writes, oldest first: the instruction
  that moved SP and where it moved it to. `set_stack_pointer_recording(false)`
  turns it off.
- **Writes to one register.** Off by default. `TranslationRuntime::watch_register(Some(n))`
  makes every instruction that writes guest register `n` record
  `(guest pc, value)` in the ring `register_history()` returns;
  `watch_register(None)` turns it off and `clear_register_history()` empties it
  between runs. The choice is made while blocks are translated, so the setter
  clears the block cache, and a run that watches nothing emits nothing at all.
  `a_watch_on_any_register_leaves_every_fixture_case_unchanged` is the proof
  that the instrument is inert.

Known limits of the register watch, both deliberate and both with the reason:

- **Vector registers are not watched.** The watch hooks the frame slot a guest
  register is stored to, and the vector file lives in `GuestMemory` rather than
  in the frame, so watching one would need a second hook in every vector
  lowering rather than one in the store every lowering already uses.
- **A write to X30 by `bl` or `blr` is not recorded.** The record is emitted at
  the end of the instruction, which is where the lowering holds nothing live in
  a host register, and a branch has already left by then. Recording it would
  mean emitting the record before the branch, where the lowering still holds the
  address and the link value in registers.
- **Watching 31 records SP twice**, once in each ring: `register_offset(31)` is
  the frame's stack-pointer slot, so a watch on it and the SP ring are the same
  writes.

## What is benchmarked today

All benchmark inputs and outputs pass through `std::hint::black_box`, so the
optimizer cannot constant-fold a workload or delete the measured code.

| Benchmark | What it measures |
| --- | --- |
| `translation-kernel-throughput/copy-1mib` | Throughput of `copy_bytes` on a 1 MiB buffer. |
| `translation-kernel-throughput/crc32c-1mib` | Throughput of CRC-32C on a 1 MiB buffer. |
| `mapped-cache-lookup/64-kib-code` | Latency of `CodeCache::lookup` for a 64 KiB payload, including file validation and the copy into an anonymous mapping. |
| `branching-decode-loop/decode-4k-mixed-instructions` | Branch-heavy decode of 4096 mixed instructions (supported arithmetic plus branches, calls, and returns), where accept/reject drives an unpredictable host branch. |
| `multi-function-call-chain/translate-4-functions` | Translation of four functions through the reference backend. |
| `multi-function-call-chain/execute-4-function-chain` | Latency of a dependent four-function execution chain where each result feeds the next call. |
| `cold-start-native-bridge/loadLibrary-getTrampoline-unload` | Full cold-start roundtrip: load a fresh bridge handle for an AArch64 `.so`, translate `add` into a new trampoline, and unload. |
| `instruction-decode-{small,medium,large}/decode-{64,256,1024}-instructions` | Standalone decoder throughput over 64, 256, and 1024 instruction streams. |

## Hardware fingerprint metadata

Every `testing-bench` artifact contains two metadata files next to
`target/criterion`:

- `metadata.txt`: commit SHA, branch, UTC timestamp, runner name, OS/kernel,
  Rust/Cargo versions, clang version, and CPU count.
- `hardware.txt`: the full `lscpu` output, CPU topology (`lscpu -e`), cache
  sizes and line sizes (`lscpu -C` plus `/sys/devices/system/cpu/cpu0/cache`),
  virtualization status (`systemd-detect-virt`, the `hypervisor` CPU flag,
  and `/sys/hypervisor/type` when present), the complete CPU flag list, and
  explicit `avx2` / `sse4_2` presence, plus memory and disk figures.

Use `hardware.txt` to classify a run before comparing numbers:

- **Different CPU model, cache size, or microarchitecture**: not comparable.
- **`hypervisor` flag or a non-`none` detect-virt value**: a cloud or VM
  run; expect noisy neighbours and frequency scaling. Compare it only with
  other runs on the same instance type.
- **Bare metal**: a run with no hypervisor flag and `detect-virt: none`.
  Cloud-vs-bare-metal comparisons are indicative at best; use the same
  Rust/Cargo versions, the same commit family, and repeated runs.
- **Feature flags**: `avx2`/`sse4_2` decide which SIMD path the copy and
  CRC-32C kernels take, so a missing flag explains large kernel deltas.

## Downloading and comparing Criterion artifacts

Each `testing-bench` run uploads one artifact, named after the CPU it ran on:

```text
criterion-report-CPU_KEY
```

For example a run on an AMD EPYC 7763 uploads
`criterion-report-amd-epyc-7763-64-core-processor`. Two runs on the same
hardware share the name, so they can be compared; a run on another CPU gets a
different one, so the two can never be confused.

With the GitHub CLI:

```sh
# List recent runs of the benchmark workflow on main.
gh run list --workflow testing-bench.yml --branch main

# Download the artifact of a specific run.
gh run download RUN_ID --name criterion-report-CPU_KEY --dir artifacts/RUN_ID
```

Substitute the run id from the list and the CPU key shown on the artifact.

The same artifact can be downloaded from the run page in the GitHub Actions
web interface.

To compare two runs:

1. Download both artifacts into separate directories (for example
   `artifacts/<sha-a>` and `artifacts/<sha-b>`).
2. Check `hardware.txt` and `metadata.txt` first: results from different
   CPUs, runner types, virtualization states, or Rust versions are not
   directly comparable.
3. Open each `target/criterion/report/index.html` and compare the
   per-benchmark estimates (mean, median, standard deviation).
4. Or compare the raw JSON, for example
   `target/criterion/translation-kernel-throughput/copy-1mib/new/estimates.json`.

Criterion's automatic "change" detection only compares against the previous
run in the same local `target` directory. Cross-artifact comparison is a
manual step; there is no automated comparison dashboard, and results are
never written back to Git. Artifacts are subject to the repository's GitHub
Actions artifact retention setting.

## Current testing boundaries

- **Instruction coverage** is limited to the reference backend's documented
  subset. A full ARM64 translator is not part of this workspace; the external
  backend adapter is only exercised for its missing-library error path in CI.
- **Native execution of the fixture** is not tested: the AArch64 `.so` is
  loaded as data and translated to x86_64. There is no AArch64 emulator in the
  harness.
- **Real ART integration** is not tested. The lifecycle is simulated at the
  `NativeBridgeItf` ABI level, without an Android runtime, device, or
  emulator.
- **Data-race detection** is stress-based by default. ThreadSanitizer is
  available on nightly (see above) but is not part of the stable CI gate.
- **Sanitizers and fuzzing** (ASan/UBSan, Miri, cargo-fuzz) are not wired into
  CI yet.
- **Cross-compiled fixtures** depend on `clang` plus `rust-lld`; local runs
  without them skip that test file with a message.

## Decode diff against capstone

The translator and the interpreter share one decoder, so a decode bug is
invisible to both of them and to any comparison between them: they agree with
each other whatever it says, and a run only shows the consequence as a wrong
value far from the cause. capstone is the only independent opinion on decode
this repository has, and `scripts/decode_diff.py` runs it over a real binary:

```sh
cargo build -p translation-core --example decode_words
./target/debug/examples/decode_words <binary> > /tmp/ours.txt
python3 scripts/decode_diff.py <binary> /tmp/ours.txt
```

It prints three numbers that matter: the classes where our mnemonic and
capstone's differ (grouped, with a count and one example each), the words we
accept that capstone refuses, and the words we refuse that capstone accepts.
Words are disassembled one at a time rather than in a linear sweep, because a
sweep stops at the first data word. Requires `capstone`.
