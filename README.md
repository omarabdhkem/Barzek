<div align="center">

# 🌉 android-oem-bridge

**An open-source ARM64-to-x86_64 NativeBridge binary translation engine foundation written in Rust & C.**

[![Rust 2024](https://img.shields.io/badge/Rust-2024%20edition-orange?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![C11 ABI shim](https://img.shields.io/badge/C-11%20ABI%20shim-blue?style=for-the-badge&logo=c)](crates/proxy-bridge/src/itf/native_bridge_itf.c)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue?style=for-the-badge)](LICENSE)
[![Release: v0.3.0-alpha](https://img.shields.io/badge/release-v0.3.0--alpha-yellow?style=for-the-badge)](#release-status-v030-alpha)
[![ARM64 -> x86_64](https://img.shields.io/badge/ARM64-%E2%86%92%20x86__64-informational?style=for-the-badge)](#architecture)

[Overview](#overview) · [Implemented](#what-is-implemented-in-v030-alpha) · [Boundaries](#current-boundaries-not-implemented) · [Architecture](#architecture) · [Quick start](#quick-start) · [Testing](#testing-and-benchmarks) · [Credits](#credits--upstream) · [بالعربية](#نظرة-عامة-بالعربية)

</div>

## Release status: `v0.3.0-alpha`

`android-oem-bridge` is a **core translation engine foundation**, not a
full-system emulator and not a complete ARMv8/v9 JIT. This release proves that
an ARM64 shared object can be loaded through the official
`NativeBridgeItf` entry points, that a function can be translated on the
x86_64 host, and that the resulting trampoline executes with the expected
result.

The release label `v0.3.0-alpha` is the project milestone name; the crate
versions in `Cargo.toml` are tracked separately.

## Overview

**What the name means.** `android-oem-bridge` is a compound of three ideas:

- **Android OEM** — the ARM64 native libraries shipped by Android device
  manufacturers (the *guest* code).
- **Bridge** — the glue that lets those libraries run on an `x86_64` host.
- **android-oem-bridge** — an implementation of that bridge at the exact
  layer Android reserves for it: the `NativeBridge` interface that ART uses
  to load and call native libraries built for another CPU architecture.

The goal is to bridge Android OEM ARM64 native libraries to `x86_64` host
systems through Android's standard `NativeBridge` interface. The project is
independent: it is not a fork of Berberis or Digitalis, and it does not build,
link, or integrate their code.

## What is implemented in `v0.3.0-alpha`

### `crates/proxy-bridge` — `NativeBridgeItf` ABI adapter

- A C11 object (`src/itf/native_bridge_itf.c`, compiled by `build.rs`)
  exports the official `NativeBridgeItf` symbol; a linker version script
  re-exports it from the cdylib artifact `libproxy_bridge.so`.
- The advertised contract is NativeBridge **version 3**
  (`isCompatibleWith` accepts `1..=3`) with a struct layout that tracks the
  version 6 declaration. Features of versions 4–8 are present as `NULL`
  fields or documented stubs and are **not advertised**.
- Callbacks forward from C into the Rust FFI implementation:
  `initialize`, `loadLibrary`, `getTrampoline`, `isSupported`,
  `isCompatibleWith`, and `getError` (plus `unloadLibrary`, `getAppEnv`,
  `getSignalHandler`, and documented namespace stubs). Both halves are linked
  into `libproxy_bridge.so`.
- A deliberately small guest loader for little-endian ELF64 `ET_DYN`
  `EM_AARCH64` images: `PT_LOAD` segments and dynamic symbols via
  `PT_DYNAMIC` (or section headers). The guest image is treated as data and
  is never executable.
- Handles, trampolines, and error strings with documented ownership and
  thread-safety rules; `getError` is thread-local.

The exact ABI table, lifecycle, ownership, and non-goals are specified in
[`docs/NATIVE_BRIDGE_CONTRACT.md`](docs/NATIVE_BRIDGE_CONTRACT.md).

### `crates/translation-core` — backends, W^X memory, cache, primitives

- A pluggable `TranslationBackend` trait (`name`, `translate`) consumed by
  the NativeBridge callbacks.
- `ReferenceBackend`, a deterministic correctness oracle that decodes and
  lowers a documented minimal subset of 64-bit ARM64 integer instructions:
  `ADD`, `SUB`, `MOV` (register), `MOVZ #imm16`, and `RET X30`, using only
  registers `X0..X7`.
- `DynamicBackend`, which delegates through `libloading` to an external
  backend when one is present. It probes `libberberis_arm64.so`,
  `libdigitalis_arm64.so`, and `libdigitalis.so` (or an explicit
  `OEM_TRANSLATION_BACKEND` path) and requires the documented adapter symbol
  `oem_translate_function_v1`. **No upstream Berberis or Digitalis library is
  bundled or integrated**; the adapter is a documented integration seam.
- W^X executable code memory: anonymous `mmap` as read/write, then
  `mprotect` to read/execute. The type system prevents a mapping from being
  writable and executable at the same time.
- A persistent code cache keyed by SHA-256 ELF digest, with the backend
  identity bound into each entry and payload checksums validated on lookup.
- x86_64 copy and CRC-32C primitives with runtime-dispatched AVX2/SSE4.2
  fast paths and portable fallbacks.

### Verification evidence

- `cargo test --workspace` includes unit tests for the backend, decoder,
  W^X transitions, cache integrity, and primitives, plus an end-to-end test
  that builds a synthetic ARM64 shared object in memory, loads it through the
  exported `NativeBridgeItf`, translates `add(x0, x1)`, executes the
  x86_64 trampoline, and asserts exact results (including `20 + 22 == 42`).
- Criterion benchmarks and archived GitHub Actions reports live on the
  `testing` branch (see [Testing and benchmarks](#testing-and-benchmarks)).

## Current boundaries (not implemented)

These are explicit non-goals of this release, not hidden gaps:

- **Not a full-system emulator and not a complete ARMv8/v9 JIT.** Only the
  instruction forms listed above are translated, with no flags, shifts,
  conditional branches, loads/stores, NEON/SVE, system instructions, or
  exception handling.
- **Partial instruction coverage.** Full A64 coverage, SIMD translation, and
  the wider register file remain future milestones.
- **No memory-model validation.** There are no litmus tests for ARM64/x86_64
  memory ordering; the translated subset has no atomics or shared memory
  semantics to exercise yet.
- **No full OEM skin booting.** There is no ART integration, no JNI
  interaction, no signal handling, and no device/emulator harness that boots
  an Android application through this bridge end to end.
- **No namespace isolation, relocations, dependency resolution, TLS,
  constructors, or JNI support.** The loader rejects these explicitly where
  relevant.
- **No production security boundary.** The bridge is a correctness-first
  proof of concept, not a sandbox between guest and host.
- **No external backend integration.** Berberis/Digitalis are referenced
  upstreams only; the adapter ABI is not exported by the real projects today.
- **No persistent cache in the trampoline path yet.** The SHA-256 code cache
  exists in `translation-core`, while `getTrampoline` currently caches
  translated code in memory per `(handle, symbol)`.
- **No performance claims.** Benchmarks cover the x86_64 primitives, cache
  lookups, and a baseline ARM64 decode path; there is no translation-throughput
  claim for this release.

## Architecture

```mermaid
graph LR
    ART["Android ART Runtime"] --> ITF["NativeBridgeItf<br/>C ABI · advertised contract v3"]
    ITF --> FFI["Rust FFI + W^X Exec Memory<br/>libproxy_bridge.so"]
    FFI --> TB["TranslationBackend<br/>trait"]
    TB --> DIG["External adapter<br/>Digitalis / Berberis<br/>(not bundled)"]
    TB --> REF["Reference translator<br/>ADD · SUB · MOV · MOVZ · RET"]
    FFI -.-> CACHE["SHA-256<br/>persistent code cache"]
```

Solid arrows are the implemented proof-of-concept path. The dashed cache
link marks a `translation-core` component that is not yet wired into
trampoline lookup, and the external adapter is a documented ABI seam rather
than an integrated upstream build.

## Quick start

Prerequisites: Rust 1.85+ (edition 2024), a C compiler for the C11 ABI shim,
and a Unix-like host (Linux or Android; `mmap`/`mprotect` are used).

```sh
# Build the NativeBridge cdylib.
cargo build --release
# Artifact: target/release/libproxy_bridge.so

# Run every unit and integration test in the workspace.
cargo test --workspace

# Compile the Criterion benchmarks without running them.
cargo bench --no-run

# Run the benchmarks locally (HTML + JSON under target/criterion).
cargo bench --workspace
```

Before sending a change, run the full validation gate:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench --no-run
```

## Testing and benchmarks

Pull requests to `main` are gated by `.github/workflows/rust-ci.yml` with the
commands above. The permanent `testing` branch runs
`.github/workflows/testing-bench.yml` on every push (and on manual dispatch):
it repeats the checks, runs `cargo bench --workspace`, and archives
`target/criterion` together with a `metadata.txt` (commit SHA, branch, UTC
timestamp, runner, Rust/Cargo versions, CPU info) as the GitHub Actions
artifact `criterion-report-testing-<sha>`. Results are never committed back
to Git.

Download and compare reports with the GitHub CLI:

```sh
gh run list --workflow testing-bench.yml --branch testing
gh run download <run-id> --name criterion-report-testing-<sha> --dir artifacts/<sha>
```

The detailed test inventory, artifact comparison steps, and current testing
boundaries are documented in
[`docs/TESTING.md`](https://github.com/omarabdhkem/android-oem-bridge/blob/testing/docs/TESTING.md)
on the `testing` branch.

## Repository layout

- `crates/translation-core` — backends, ARM64 subset decoder, x86_64
  lowering, W^X memory, SHA-256 cache, and primitives.
- `crates/proxy-bridge` — `NativeBridgeItf` C11 shim, Rust callbacks, guest
  ELF loader, and end-to-end test.
- `docs/NATIVE_BRIDGE_CONTRACT.md` — the pinned ABI contract and its limits.
- `.github/workflows/` — strict PR CI and the `testing` benchmark workflow.
- `AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md` — governance and contribution
  rules.

## Credits & upstream

- **[Google AOSP Berberis](https://android.googlesource.com/platform/frameworks/libs/binary_translation/+/refs/heads/main/)**
  — AOSP's binary-translation framework and the upstream design reference.
- **[DigitalisX64](https://github.com/DigitalisX64/digitalis)** — an
  ARM64-to-x86_64 Android translation project built on Berberis.
- The `NativeBridgeItf` layout follows the public ART header
  `libnativebridge/include/nativebridge/native_bridge.h`.

No upstream code is vendored, built, or linked in this repository. Licensed
under [Apache-2.0](LICENSE).

---

## نظرة عامة بالعربية

**معنى الاسم:** `android-oem-bridge` يعني «جسر Android OEM»: يربط المكتبات
الأصلية (native) المبنية بمعمارية ARM64 والمقدَّمة من شركات تصنيع أجهزة
Android (OEM) بأنظمة المضيف `x86_64` عبر واجهة `NativeBridge` القياسية التي
يستخدمها ART لتحميل المكتبات الأصلية واستدعائها.

**الغرض:** توفير أساس محرك ترجمة ثنائية (binary translation) مفتوح المصدر
يحوّل تعليمات ARM64 إلى `x86_64`، ويقدّم الواجهة الرسمية `NativeBridgeItf`
حتى يتمكن وقت تشغيل Android من تحميل المكتبة الأصلية واستدعاء دوالها.

**ما تقدّمه النسخة `v0.3.0-alpha`:**

- واجهة `NativeBridgeItf` مبنية بشيم C11 بعقد معلن للإصدار 3، مع تخطيط بنية
  متوافق مع تعريف الإصدار 6، وتوجيه الاستدعاءات (`initialize`,
  `loadLibrary`, `getTrampoline`, `isSupported`, `isCompatibleWith`,
  `getError`) إلى تنفيذ Rust داخل `libproxy_bridge.so`.
- محمّل صغير لصور ELF64 من نوع `ET_DYN` بمعمارية `EM_AARCH64` يعالج مقاطع
  `PT_LOAD` والرموز الديناميكية، مع معاملة الصورة الأصلية كبيانات غير قابلة
  للتنفيذ.
- واجهة `TranslationBackend` قابلة للتوصيل، ومترجم مرجعي حتمي لمجموعة محدودة
  وموثّقة من تعليمات ARM64 (`ADD`, `SUB`, `MOV`, `MOVZ`, `RET X30`) باستخدام
  السجلات `X0..X7` فقط، مع دعم تفويض خارجي عبر محوّل `oem_translate_function_v1`
  (لا تُضمَّن مكتبات Berberis/Digitalis في المستودع).
- ذاكرة تنفيذية بتقييد `W^X`: تخصيص `mmap` قابل للكتابة ثم `mprotect` للتنفيذ.
- كاش دائم بمسارات SHA-256 لبصمة ELF، وبدائل أولية للنسخ وCRC-32C مع تسريع
  AVX2/SSE4.2 يتم اختياره وقت التشغيل.
- اختبار شامل من الطرفين: بناء كائن ARM64 اصطناعي، تحميله عبر
  `NativeBridgeItf`، ترجمة الدالة `add`، تنفيذ القفزة الناتجة، والتحقق من
  النتائج الدقيقة.

**الحدود الحالية:** هذه ليست محاكيًا كاملًا للنظام ولا مترجمًا JIT كاملًا
لمعمارية ARMv8/v9. لا توجد بعد تغطية كاملة للتعليمات، ولا اختبارات litmus
لنموذج الذاكرة، ولا إقلاع كامل لواجهة OEM عبر ART، ولا تكامل فعلي مع
Berberis/Digitalis، ولا عزل مساحات أسماء أو دعم relocations أو JNI، ولا حدود
أمنية إنتاجية. تغطية التعليمات الحالية جزئية وتقتصر على المجموعة الموثّقة.

---

<div align="center">

**[Apache-2.0](LICENSE)** · Built with Rust and a C11 ABI shim.

</div>
