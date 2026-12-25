<div align="center">

# Barzek

*From برزخ, the barrier between two worlds, which is what a translator is.*

**A proof-of-concept Android `NativeBridge` in Rust and C. It loads an AArch64 ELF library through the official `NativeBridgeItf` entry points and runs a documented subset of ARM64 integer and control-flow instructions on x86_64.**

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue?style=for-the-badge)](LICENSE)
[![Rust 1.90+](https://img.shields.io/badge/Rust-1.90%2B%20%C2%B7%20edition%202024-orange?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![Status: alpha proof of concept](https://img.shields.io/badge/status-alpha%20proof%20of%20concept-yellow?style=for-the-badge)](#project-status)
[![Milestone: v1.0.0](https://img.shields.io/badge/milestone-v1.0.0-blue?style=for-the-badge)](#v100)

[What a run looks like](#what-a-run-looks-like) · [Implemented](#what-is-implemented) · [Not implemented](#what-is-not-implemented) · [Architecture](#architecture) · [Quick start](#quick-start) · [Testing](#testing-and-benchmarks) · [Roadmap](#roadmap) · [Changelog](CHANGELOG.md) · [بالعربية](#نظرة-عامة-بالعربية)

</div>

## What a run looks like

Real output, not a mock-up. The end-to-end test loads a synthetic AArch64 shared
object through the exported `NativeBridgeItf` callbacks, asks for a trampoline,
calls it, then asks for one the subset cannot carry. Reproduce it with
`cargo test -p proxy-bridge --test e2e_native_bridge -- --nocapture`; this is
that command's output on commit `79a9755`, Rust 1.90.0, x86_64 Linux:

```text
initialize("arm64") -> true
isCompatibleWith(3) -> true, isCompatibleWith(6) -> false
isSupported(libsynthetic_arm64.so) -> true
loadLibrary(libsynthetic_arm64.so) -> 0x1
getTrampoline(handle, "add", "JJJ") -> 0x7fecc7748000
add(20, 22) -> 42
getTrampoline(handle, "div", "JJJ") -> refused:
  getTrampoline: unsupported ARM64 instruction 0x9ac10c00 at code offset 0
unloadLibrary(handle) -> 0, then -1 for the stale handle
```

The handles and the trampoline address are addresses from that run and change
between runs; the values after `->` that are not addresses are asserted by the
test. Two lines are the project in miniature: `add(20, 22) -> 42` is guest
ARM64 executed as generated x86_64, and the refused trampoline names the
encoding it could not lower and where it sits, rather than returning a
plausible wrong answer.

## Project status

`Barzek` is an **alpha proof of concept**. It exists to answer one
narrow question with code: can an AArch64 shared object be loaded through the
official `NativeBridgeItf` entry points, translated on the x86_64 host, and
executed with the correct result? Today the translator lowers every instruction
the decoder produces, including flags and control flow, to x86-64. A word the
decoder refuses is reported as `UnsupportedInstruction` by both backends: there
is no silent fallback and no partial translation.

What it is not is one list, in
[What is not implemented](#what-is-not-implemented), so a reader meets the
limits once and in the place a reviewer looks for them.

A few rules this README follows, because they are the first thing a reviewer
checks:

- Every capability listed under [What is implemented](#what-is-implemented)
  is covered by a test in this repository.
- The only speed numbers in this README are the measured medians in
  [Measured performance](#measured-performance), recorded next to the
  workload and hardware they came from (milestone M6 of the v0.5 plan).
- The NativeBridge path chooses translator or interpreter once per function,
  before any guest code runs. An instruction neither can execute is reported
  explicitly, with no partial translation.

Crate versions in `Cargo.toml` are `0.6.0`, which is behind the milestone
label. They are tracked separately from it, and that gap is recorded here and in
the changelog rather than hidden.

## v1.0.0

The latest release, and the first complete one: every milestone in the plan has
shipped. It adds M4b, the randomized differential oracle, in both parts. A
seeded generator emits 256 ARM64 instruction sequences per run and every one
runs through the interpreter and through the translator, which must agree on the
return value, all 31 registers, `SP`, `NZCV` and the final guest memory image.
The same corpus is adjudicated against qemu-aarch64 by
`scripts/oracle-harness.py`, which builds one static aarch64 program per case,
runs it under the emulator and compares the same state. Both are steps in the
differential CI job. The measured table below was re-measured on this engine and
every row is labelled with the host it came from.

Three limits the list further down used to state stopped being true after this
release and were fixed rather than deleted: a seventh argument reaching the guest
as zero, `F` and `D` being accepted although floating-point registers are not
marshalled, and translated code having no step limit. PR #63 refuses the first
two at `getTrampoline` and charges the third against the same 1,000,000-step
budget the interpreter uses.

That is a statement about the roadmap's specification, not about running
Android applications: the non-goals below still hold, and the status badge at
the top still says alpha proof of concept.

### Before v1.0.0

`v0.9.0` (the register forms of `LSL` and `LSR`), `v0.8.0` (register-offset
loads and stores), `v0.7.0` (`EXTR` and `ADRP`), `v0.6.0-alpha` (a wider
decoder) and the v0.5 milestone are release history and live in
[`CHANGELOG.md`](CHANGELOG.md), one entry per tag with the pull requests behind
it.

### Measured performance

`cargo bench -p translation-core --bench backend_comparison` runs the
`ARRAY_SUM` fixture from
`crates/translation-core/tests/fixtures/arm64_algorithms.rs`: a loop with
`CBZ`/`CBNZ` conditionals and post-index `LDR` memory accesses that sums a
1024-element `u64` guest array (8 KiB) with wrapping 64-bit `ADD`. All three
paths receive the same input, a deterministic non-zero ramp `1, 2, ..., 1024`
written into the array before Criterion starts timing. The interpreter
executes the `InterpreterBackend` plan through `ReferenceInterpreter::execute`
over a `GuestMemory` holding the ramp; the translator lowers the fixture once
with `TranslatorBackend` and runs the generated x86_64 code through the
bridge's public `create_translated_trampoline`. That stub allocates a fresh
`GuestMemory` on every call, so the translator timing includes the allocation.
The benchmark adds a small wrapper that points the block at a caller-owned
`GuestMemory` holding the same ramp while it runs.
The native C reference implements the same array-sum algorithm in
`crates/translation-core/benches/backend_comparison_reference.c`, compiled at
benchmark start with the system C compiler (`-O2`) and called directly on the
same ramp. Translation and C compilation happen before Criterion starts timing,
and setup asserts that all three paths return the same non-zero result.

Medians are the `median.point_estimate` values from Criterion's
`estimates.json`. Two hosts are behind this table and their rows are not
comparable: the `v0.5.0-alpha` and `v0.9.0` rows were measured in a 4-vCPU
GitHub Codespace, and the `v1.0.0` row on a GitHub Actions `ubuntu-latest`
runner. The native C row shows what that difference does on its own, so compare
rows within one host, and compare a managed path to the native reference from
the same run. That ratio is a within-host number and does not travel between
machines.

The `v0.9.0` row's environment line used to name the CPU and the compiler but
not the host, which made it read as a runner measurement. It was a Codespace
measurement. The line is corrected here and the numbers are unchanged.

| Path | `v0.5.0-alpha` | `v0.9.0` | `v1.0.0` |
| --- | --- | --- | --- |
| Interpreter (`ReferenceInterpreter`) | 12.810015 µs | 13.800280 µs | 6.100598 µs |
| Translator (`TranslatorBackend` + bridge trampoline) | 6.320022 µs | 6.963660 µs | 3.314313 µs |
| Native C reference (`array_sum.c`) | 0.375460 µs | 0.375000 µs | 0.249300 µs |
| Interpreter ÷ native C, same run | 34.12× | 36.80× | 24.47× |
| Translator ÷ native C, same run | 16.83× | 18.57× | 13.29× |

Hosts: the first two columns are a 4-vCPU Codespace with CPU `AMD EPYC 7763
64-Core Processor`; the third is a GitHub Actions `ubuntu-latest` runner
(workflow run `51747519524`, commit `876bafd`). The native reference
moved 1.50× between the two hosts, and the managed paths moved more than that,
so the ratio changed with the host rather than with the engine: `v1.0.0` added a
randomized differential oracle and changed no lowering. The lower ratios in the
third column are a host effect, not a speedup claim.

Between the two Codespace columns the host is the same (native C within 0.1%),
so that comparison is real: `v0.6` through `v0.9` made the interpreter 7.7%
slower and the translator 10.2% slower than `v0.5.0-alpha`. What grew in
between: arithmetic immediates with flags, MADD/MSUB/UMULH/EXTR, `mov Xd, xzr`,
register-offset loads and stores, and the register forms of LSL and LSR. Each
of those widened the decode and execute tables and the lowering match that runs
on every instruction, which is where the time went.

These are synthetic fixture measurements, not Android application numbers.

A release is cut by `.github/workflows/release-artifacts.yml`. It runs the
same gate as CI, then builds two bundles and checks them before anything is
uploaded: a runtime bundle (`libproxy_bridge.so`, `README.md`, `LICENSE`,
`SHA256SUMS.txt`) and a clean source bundle with no agent or dev files in it.
The same workflow can be dispatched by hand with a tag and `dry_run: true`,
which builds, verifies, and prints the asset names, sizes and checksums
without uploading anything or touching the release page.

## Overview

The name comes from برزخ, the barrier between two worlds. The project sits on
one layer of the Android stack:

- **Android OEM**: the ARM64 native libraries shipped by device vendors
  (the *guest* code).
- **Bridge**: the glue that lets those libraries run on an `x86_64` host.
- **NativeBridge**: the interface ART already reserves for exactly this:
  loading and calling native libraries built for another CPU architecture.

The project is independent. It is not a fork of Berberis or Digitalis, and it
does not build, link, or vendor their code; they are design references and a
documented integration seam (see [External backend](#external-backend-seam)).

## What is implemented

### `crates/proxy-bridge`: `NativeBridgeItf` ABI adapter

- A C11 object (`src/itf/native_bridge_itf.c`, compiled by `build.rs`) exports
  the official `NativeBridgeItf` symbol, and a linker version script
  re-exports it from the cdylib artifact `libproxy_bridge.so`.
- The advertised contract is NativeBridge **version 3**
  (`isCompatibleWith` accepts `1..=3`), with a struct layout that tracks the
  version 6 declaration. Versions 4–8 fields are present as `NULL` fields or
  documented stubs and are **not advertised**.
- Callbacks forward from C into Rust: `initialize`, `loadLibrary`,
  `getTrampoline`, `isSupported`, `isCompatibleWith`, `getError`,
  `unloadLibrary`, `getAppEnv`, `getSignalHandler`, plus the documented
  namespace stubs.
- A small guest loader for little-endian ELF64 `ET_DYN` `EM_AARCH64` images:
  `PT_LOAD` segments and dynamic symbols through `PT_DYNAMIC` (or section
  headers). The guest image is treated as data and is never executable.
- Handles, trampolines, and error strings with documented ownership and
  thread-safety rules; `getError` is thread-local.
- `getTrampoline` consults the persistent code cache before translating, when
  the host names a cache directory, and caches trampolines in memory per
  `(handle, symbol)` for the lifetime of the loaded library either way.

The exact ABI table, lifecycle, ownership, and non-goals are specified in
[`docs/NATIVE_BRIDGE_CONTRACT.md`](docs/NATIVE_BRIDGE_CONTRACT.md).

### `crates/translation-core`: backends, W^X memory, cache, helpers

- A pluggable `TranslationBackend` trait (`name`, `translate`).
- `ReferenceInterpreter`, a deterministic correctness oracle for the
  [supported instructions](#supported-instructions). It tracks `NZCV`, runs on
  a virtual `GuestMemory` image (guest pointers are never host pointers),
  rejects branches that leave the function body, and enforces a step budget
  capped at `MAX_EXECUTION_STEPS` (1,000,000).
- `InterpreterBackend` and `TranslatorBackend`, both implementing
  `TranslationBackend`. `TranslatorBackend` lowers every instruction the
  decoder produces directly to x86_64 and never falls back by itself.
- `DynamicBackend`, which delegates through `libloading` to an external
  backend when one is present. It probes `libberberis_arm64.so`,
  `libdigitalis_arm64.so`, and `libdigitalis.so` (or an explicit
  `OEM_TRANSLATION_BACKEND` path) and requires the documented adapter symbol
  `oem_translate_function_v1`. **No upstream Berberis or Digitalis library is
  bundled or integrated.**
- W^X executable code memory: anonymous `mmap` as read/write, then
  `mprotect` to read/execute. The type system prevents a mapping from being
  writable and executable at the same time.
- A persistent code cache keyed by a SHA-256 ELF digest, with the symbol, its
  ELF offset and size, backend identity, and lowering-subset version bound
  into each entry and payload checksums validated on every `getTrampoline`
  lookup. It is used only when the host names a directory for it; there is no
  default under the shared temporary directory, because an entry's checksum
  lives in the entry and a shared writable root is what another user would
  need to plant one.
- x86_64 copy and CRC-32C helpers with runtime-dispatched AVX2 and SSE4.2
  fast paths and portable fallbacks. These accelerate memory copies and
  checksums for the cache; they do not translate instructions faster.

### Supported instructions

| Group | Forms |
| --- | --- |
| Arithmetic, 64-bit | `ADD`/`SUB` (register, shifted register, immediate) |
| Arithmetic, 32-bit | `ADD`/`SUB` (shifted register, immediate) |
| Logical and moves, 64 and 32-bit | `AND`/`ORR`/`EOR` (shifted register, immediate), `MOV`, `MOVZ`, `MOVK`, `CSEL` |
| Shifts, 64-bit | `LSL`/`LSR`/`ASR` (immediate); `LSL`/`LSR` (register); `EXTR` |
| Multiply | `MADD`/`MSUB`, `UMULH` |
| Compare | `CMP` (register, immediate) |
| Branches | `B`, `BL`, `B.cond` (all conditions), `CBZ`/`CBNZ`, `TBZ`/`TBNZ`, `RET X30` |
| Memory | 64-bit `LDR`/`STR` (offset, pre-index, post-index, register offset) and `LDP`/`STP`; byte, halfword and word `LDR`/`STR` (unsigned offset, register offset); `LDRSW` (register offset) |
| Other | `ADRP`; hint instructions such as `NOP` and `BTI`, executed as no-ops |

Operand restrictions apply to some forms. Anything else returns
`UnsupportedInstruction` or `UnsupportedRegister`. Branches, including `BL`,
must stay inside the function.

`DynamicBackend` is the documented seam for a real upstream backend. The
adapter ABI (`oem_translate_function_v1`) is defined in
`crates/translation-core/src/backend.rs`. The real Berberis and Digitalis
projects do not export it today; wiring one up is future work, and nothing in
this repository claims otherwise.

### Verification evidence

- `cargo test --workspace` covers the decoder, the interpreter's algorithm
  tests, a decoder differential test against an independent oracle table, W^X
  transitions, cache integrity, the primitives, and an end-to-end test that
  builds a synthetic
  AArch64 shared object in memory, loads it through the exported
  `NativeBridgeItf`, translates `add(x0, x1)`, executes the x86_64
  trampoline, and asserts exact results (including `20 + 22 == 42`) with
  the NativeBridge translator path exercised end to end.
- Pull requests and pushes to `main` run the full gate in
  `.github/workflows/rust-ci.yml` (format, build, clippy, tests, bench
  compile). Pushes to `main` that touch `crates/` or the Cargo files also run
  the benchmark workflow, which archives the Criterion output as a build
  artifact.

## What is not implemented

These are explicit non-goals of this release, not hidden gaps:

- **Not a full-system emulator and not a complete ARMv8/v9 JIT.** Only the
  [supported instructions](#supported-instructions) run. There is no floating
  point arithmetic, NEON/SVE, atomics, system calls or exception handling, and
  32-bit (W-register) support is partial.
- **Only six integer arguments are carried.** The trampoline forwards the six
  System V argument registers to `X0..=X5`. `getTrampoline` refuses a shorty
  that declares a seventh parameter, and refuses `F` and `D` parameters and
  returns, because floating-point registers are not marshalled; none of them
  can reach the guest as a silent zero.
- **The step budget is charged per basic block.** A translated block charges
  every executed guest instruction against the same 1,000,000-step budget the
  interpreter uses, and leaves with the interpreter's own error when it is
  spent. The charge happens at block entry, so the budget is exact for a
  straight-line block but the two paths can trip at points up to one block
  length apart.
- **No host pointers and no calls back into the host.** Guest memory is a
  private virtual image.
- **No ART integration.** Nothing here boots an app, loads a real OEM
  library end to end, or calls into the JVM.
- **No namespace isolation, relocations, dependency resolution, TLS,
  constructors, or JNI support.** The loader rejects these explicitly where
  relevant.
- **No memory-model validation.** No litmus tests for ARM64/x86_64 ordering;
  the translated subset has no atomics or shared memory semantics yet.
- **No production security boundary.** This is a correctness-first proof of
  concept, not a sandbox between guest and host.
- **No external backend integration.** The adapter ABI is a seam; the real
  Berberis and Digitalis projects do not export it.
- **No Android application performance claims.** The measured numbers in
  [Measured performance](#measured-performance) cover one synthetic fixture
  on the recorded `x86_64` machine, not throughput or latency of an Android
  app, a real OEM library, or ARM64 code outside the documented subset.

## Architecture

```mermaid
graph LR
    ART["Android ART Runtime"] --> ITF["NativeBridgeItf<br/>C ABI · advertised contract v3"]
    ITF --> FFI["Rust FFI + W^X Exec Memory<br/>libproxy_bridge.so"]
    FFI --> TB["TranslationBackend<br/>trait"]
    TB --> TI["TranslatorInterpreterBackend<br/>translator first · interpreter fallback"]
    TB --> TR["TranslatorBackend<br/>no fallback"]
    TB --> IN["InterpreterBackend<br/>bounded reference interpreter"]
    TB --> DIG["External adapter<br/>Digitalis / Berberis<br/>(not bundled)"]
    FFI --> CACHE["SHA-256<br/>persistent code cache"]
```

`InterpreterBackend` and `TranslatorBackend` implement `TranslationBackend`.
`TranslatorInterpreterBackend` also implements `TranslationBackend`, uses the
translator first, and falls back to the bounded reference interpreter only when
the translator reports an unsupported instruction. The choice is made per
function, and the NativeBridge trampoline path selects this backend. Today every
decoded instruction is lowered, so the fallback is reached only when the decoder
refuses a word, and the interpreter refuses that word as well.

Solid arrows are the implemented proof-of-concept path, including persistent
cache lookup before translation. The external adapter is a documented ABI
seam rather than an integrated upstream build.

## Quick start

Prerequisites: Rust 1.90+ (edition 2024), a C compiler for the C11 ABI shim,
and a Unix-like host (Linux or Android; `mmap`/`mprotect` are used). The
repository also ships a devcontainer with the Rust, Java, and Android NDK
toolchains.

### Why the minimum is 1.90

Below Rust 1.90 the compiler emits its own anonymous version script when it
links a cdylib. ld refuses to combine that with the named version script in
crates/proxy-bridge/src/itf/exports.map, so libproxy_bridge.so does not link
at all (ld.bfd: anonymous version tag cannot be combined with other version
tags). 1.90 is the first release where the two coexist, so it is the lowest toolchain this repository actually builds on.

```sh
# Build the NativeBridge cdylib.
cargo build --release
# Artifact: target/release/libproxy_bridge.so

# Run every unit and integration test in the workspace.
cargo test --workspace

# Compile the Criterion benchmarks without running them.
cargo bench --no-run

# Run the benchmarks locally (reports under target/criterion).
cargo bench --workspace
```

Before sending a change, run the full validation gate:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench --no-run
```

The workspace builds on an x86_64 host. `translation-core` translates guest
AArch64 into x86_64 and executes it, and `translator.rs` assembles x86_64 helper
stubs at build time, so an Android aarch64 cross-build cannot work; the old
`make cross-compile` target was removed for that reason.

## Testing and benchmarks

Pull requests to `main` and pushes to `main` are gated by
`.github/workflows/rust-ci.yml`: formatting, debug and release builds,
Clippy with `-D warnings`, the test suite, and a benchmark compile check.
It also includes the Differential interpreter vs translator job, which runs
`cargo test -p translation-core --test differential --locked`, and the
Minimum supported Rust version job, which builds the workspace with Rust
1.90.0.

`.github/workflows/testing-bench.yml` runs on pushes to `main` that change
files under `crates/`, `Cargo.toml`, `Cargo.lock`, or the workflow itself, and
on manual dispatch. It checks formatting, runs Clippy and the tests (requiring
the cross-compilation toolchain), runs `cargo bench --workspace`, and uploads
the Criterion reports with run metadata and a hardware fingerprint as an
Actions artifact named for the CPU model.

The detailed test inventory and artifact comparison steps are documented in
[`docs/TESTING.md`](https://github.com/omarabdhkem/Barzek/blob/main/docs/TESTING.md).

**What the benchmarks measure today:** the AVX2/SSE4.2 copy and CRC-32C
helpers, persistent-cache lookup latency, decoder/decode workloads, NativeBridge
cold-start translation, and the M6 `backend_comparison` benchmark that compares
the interpreter, the translator through the bridge trampoline, and a native C
reference on the same array-sum fixture (results in
[Measured performance](#measured-performance)).

## Repository layout

- `crates/translation-core`: backends, AArch64 subset decoder, x86_64
  lowering, W^X memory, SHA-256 cache, and copy/CRC helpers.
- `crates/proxy-bridge`: `NativeBridgeItf` C11 shim, Rust callbacks, guest
  ELF loader, and the end-to-end test.
- `docs/NATIVE_BRIDGE_CONTRACT.md`: the pinned ABI contract and its limits.
- `.github/workflows/`: pull request CI, the benchmark workflow, and the
  release workflow.
- `CONTRIBUTING.md`: the contribution workflow.
- `CHANGELOG.md`: every tag, reconstructed from the tags and merged pull
  requests.

## Roadmap

Every milestone in [issue #18, "v0.5 plan: from interpreter to
translator"](https://github.com/omarabdhkem/Barzek/issues/18) has
shipped. `M1` through `M6` all landed before the first tag, `v0.5.0-alpha`
(`e232c2c`); `v0.6`, `v0.7` and `v0.8` were decoder and lowering coverage
after it. v0.9 added the register forms of `LSL` and `LSR`, the last
instructions the differential suite rejected by name. M4b, the randomized
differential oracle, closed in two parts: the corpus against the interpreter and
the translator in `v0.10.0`, and its adjudication against qemu-aarch64 in
`v1.0.0`, the first complete release.

[`docs/ROADMAP.md`](docs/ROADMAP.md) carries the milestone to tag to merge
commit mapping and is the source of truth here.

| Milestone | Scope | Shipped in |
| --- | --- | --- |
| M1 | Separate the interpreter from the translator behind explicit backends | `v0.5.0-alpha` |
| M2 | Differential harness: translator output must match the interpreter | `v0.5.0-alpha` |
| M3 | Translator v1: straight-line code, no flags | `v0.5.0-alpha` |
| M4 | NZCV flags and control flow | `v0.5.0-alpha` |
| M5 | Wire the persistent cache into the trampoline path | `v0.5.0-alpha` |
| M6 | Measure honestly, then publish the numbers in this README | `v0.5.0-alpha` |
| M4b | Randomized differential oracle | `v0.10.0`, `v1.0.0` |

Nothing in that plan makes a full Android app boot. NEON/SVE, atomics,
signals, TLS, relocations, ART, and JNI stay out of scope.

## Contributing

Read [`CONTRIBUTING.md`](CONTRIBUTING.md) before opening a pull request, and
[`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) for community expectations.
Security reports go through [`SECURITY.md`](SECURITY.md), not public issues.
[`CHANGELOG.md`](CHANGELOG.md) lists every tag with the pull requests behind it.

## Credits & upstream

- **[Google AOSP Berberis](https://android.googlesource.com/platform/frameworks/libs/binary_translation/+/refs/heads/main/)**:
  AOSP's binary-translation framework and the upstream design reference.
- **[DigitalisX64/digitalis](https://github.com/DigitalisX64/digitalis)**: an
  ARM64-to-x86_64 Android translation project built on Berberis.
- The `NativeBridgeItf` layout follows the public ART header
  `libnativebridge/include/nativebridge/native_bridge.h`.

No upstream code is vendored, built, or linked in this repository. Licensed
under [Apache-2.0](LICENSE).

---

## نظرة عامة بالعربية

`Barzek` نموذج أولي (proof of concept) لواجهة Android
`NativeBridge`: يحمّل مكتبة أصلية مبنية لمعمارية ARM64 (ملف ELF64 من نوع
`ET_DYN` بمعمارية `EM_AARCH64`) عبر الواجهة الرسمية `NativeBridgeItf`، ثم
يترجم مجموعة صغيرة من تعليمات ARM64 إلى `x86_64` وينفّذها على المضيف.

**ما يعمل فعلاً في هذه النسخة:**

- واجهة `NativeBridgeItf` مكتوبة بشيم C11 بعقد معلن للإصدار 3، مع تخطيط
  بنية متوافق مع تعريف الإصدار 6، وتوجيه الاستدعاءات إلى تنفيذ Rust داخل
  `libproxy_bridge.so`.
- محمّل صغير لصور ELF64 (`ET_DYN` / `EM_AARCH64`) يعالج مقاطع `PT_LOAD`
  والرموز الديناميكية، مع معاملة الصورة الأصلية كبيانات غير قابلة للتنفيذ.
- مترجم من ARM64 إلى `x86_64` يدعم الـflags والفروع والـloops، ويترجم كل
  تعليمة يفكّها المُفكِّك. أي كلمة يرفضها المُفكِّك تُرفض بخطأ صريح من المسارين،
  دون ترجمة جزئية ودون رجوع صامت.
- التعليمات المدعومة: العمليات الحسابية والمنطقية، والإزاحات، والمقارنة،
  والفروع، والتحميل والتخزين، مع دعم جزئي لصيغ 32-bit. التفاصيل في
  [الجدول](#supported-instructions)، وأي تعليمة أخرى تُرفض بخطأ صريح.
- ذاكرة تنفيذية بتقييد `W^X`: تخصيص قابل للكتابة ثم تحويله للتنفيذ فقط.
- كاش دائم ببصمة SHA-256 موصول بمسار الـtrampoline.

**ما لا تعمله النسخة الحالية:** ليست محاكيًا كاملًا ولا مترجمًا JIT كاملًا
لمعمارية ARMv8/v9، ولا يوجد تكامل مع ART، ولا دعم لـNEON/SVE أو
relocations أو TLS أو JNI، ولا عزل مساحات أسماء.

**قيود مهمة:**

- يُمرَّر ستة معاملات صحيحة كحد أقصى؛ الـshorty الذي يعلن معاملًا سابعًا يُرفض
  في `getTrampoline` بدلًا من أن يصل صفرًا.
- معاملات `F` و`D` غير مدعومة، والـshorty الذي يستخدمها يُرفض صراحةً.
- الكود المترجم يستهلك من نفس ميزانية الخطوات (1,000,000) ويخرج بخطأ المفسّر
  نفسه عند نفادها.
- لا دعم لمؤشرات المضيف (host pointers) ولا للاستدعاء الراجع إلى المضيف.

الأرقام المنشورة في قسم Measured performance قياسات لاختبار اصطناعي واحد،
مسجّلة على الإصدارات v0.5.0-alpha وv0.9.0 وv1.0.0، وكل عمود يبيّن
الجهاز الذي قيس عليه. وليست أرقام أداء لتطبيق Android، ولا تُقارن الأعمدة بين
أجهزة مختلفة.

---

<div align="center">

**[Apache-2.0](LICENSE)** · Rust and a C11 ABI shim.

</div>
