# android-oem-bridge

[![Rust](https://img.shields.io/badge/Rust-2024%20edition-orange?logo=rust)](https://www.rust-lang.org/)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)

An early-stage Rust toolkit for analyzing Android OEM ROMs and APKs, inspecting
OTA packages, and preparing starter compatibility artifacts for x86_64 Android
environments that need ARM64 OEM components. It complements (but does not
replace) Android's package manager, linker, Binder/AIDL/HIDL runtime, or an
ARM64 translation runtime such as Digitalis/Berberis.

## Workspace crates

| Crate | Purpose |
| --- | --- |
| `rom-analyzer` | Scans extracted ROM trees, APKs, ELF files, and supported ext4/EROFS images. Produces a machine-readable `bridge-plan.json` and a Markdown report with architecture, dependencies, OEM HALs, and compatibility classifications. |
| `rom-fetcher` | Inspects OTA ZIP contents and partition sizes, then generates a shell script for selectively extracting UI-related partitions. |
| `test-fixtures` | Provides `gen-mock-rom` and reusable synthetic HyperOS, OxygenOS, and One UI ROM fixtures for tests and smoke runs. |
| `oem-runner` | Prepares a starter Waydroid overlay bundle: OverlayFS mount/unmount scripts, synthesized host properties, and Android init service declarations. |
| `logcat-doctor` | Groups common OEM-porting failures from a logcat file and writes evidence and suggested next steps to `fix-suggestions.json`. |
| `proxy-bridge` | Exposes a small Rust/C ABI callback library. It is not a JNI implementation or an Android NativeBridge/Digitalis runtime. |
| `translation-core` | Provides an ELF-SHA-256 keyed disk cache with memory-mapped snapshots and x86_64 copy/CRC-32C fast paths. It does not yet execute translated code or implement Android's NativeBridge ABI. |
| `hal-mocks` | Provides a process-local Rust registry with simple fingerprint, charging, and sensor stubs; it does not register Binder services. |

## Architecture

```text
 OEM OTA ZIP
     |
     v
 rom-fetcher --inspect / --extract-script
     |
     v
 Extracted ROM tree + APKs + supported filesystem images
     |                                      logcat text
     v                                           |
 rom-analyzer --> bridge-plan.json              v
     |                                  logcat-doctor
     |                                           |
     +--> oem-runner --> starter overlay bundle  +--> fix-suggestions.json
                              |
                              v
                  reviewed/custom Android image
                              |
                 x86_64 Android + compatible
                  external ARM64 translation
```

`proxy-bridge` and `hal-mocks` are starter components used to explore possible
compatibility boundaries; they are not yet wired into a complete Android
runtime or device image.

The `external/digitalis` submodule pins Digitalis's Android 16 integration
repository. Digitalis is built as part of a compatible AOSP product using its
own `repo` manifest and build process; this Cargo workspace does not compile
Digitalis or provide its NativeBridge callbacks. `translation-core` currently
contains reusable cache and x86_64 primitives, not an ARM64 instruction
translator. Its Criterion benchmarks measure those primitives and cache
lookups, not end-to-end translation speed. Run them with
`cargo bench -p translation-core --bench translation_bench`.

## Quick start

Requirements: Rust 1.85 or newer. The end-to-end fixture script also requires
Bash and Python 3.

```sh
cargo build --workspace
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

Generate and analyze a synthetic ROM:

```sh
cargo run -p test-fixtures --bin gen-mock-rom -- \
  --oem hyperos --out-dir /tmp/mock-rom
cargo run -p rom-analyzer -- \
  --output-dir /tmp/bridge-plan /tmp/mock-rom
```

Prepare a starter bundle from an extracted ROM dump and a Waydroid rootfs:

```sh
cargo run -p oem-runner -- prepare \
  --rom-dir /path/to/rom-dump \
  --waydroid-dir /path/to/waydroid-rootfs \
  --out-dir /tmp/oem-bundle \
  --analysis /tmp/bridge-plan/bridge-plan.json \
  --dry-run
```

Remove `--dry-run` to write the bundle files. Review generated scripts and
properties before using them; this command does not build or install a
flashable image.

Inspect an OTA and diagnose a logcat file:

```sh
cargo run -p rom-fetcher -- inspect /path/to/ota.zip
cargo run -p rom-fetcher -- extract-script /path/to/ota.zip \
  --out-dir /tmp/ui-rom
cargo run -p logcat-doctor -- analyze /path/to/logcat.txt
```

The extraction command generates a script; review it and install any required
OTA extraction tools before running it. `logcat-doctor` writes
`fix-suggestions.json` in the current directory.

Run the analyzer fixture smoke test:

```sh
./scripts/e2e_smoke_test.sh
```

## Current boundaries

- `rom-analyzer` classifies and reports artifacts; it does not create missing
  libraries or implement OEM interfaces.
- `oem-runner` only generates starter files for selected UI-related overlay
  paths. Its init declarations refer to `/system/bin/oem-hal-mock`, but this
  workspace does not yet build that Android service executable.
- `hal-mocks` is not an Android Binder service and cannot by itself satisfy
  `ServiceManager`, AIDL, or HIDL clients.
- `proxy-bridge` exports a small C ABI, not JNI methods or Android's
  `NativeBridgeItf`. Integrating Digitalis/Berberis requires a compatible
  external Android system image and its own build/configuration steps.
- `translation-core` does not yet implement the `NativeBridgeCallbacks` v1-v6
  table, C++ API trampolines, JIT/AOT code generation, or Android image
  integration. The code cache stores validated backend output supplied by a
  future translation backend; the SIMD helpers are not a replacement for
  Digitalis's ARM64 instruction lowering.
- No command in this workspace produces or flashes a complete Waydroid image.
  Follow [the Waydroid integration guide](docs/WAYDROID_INTEGRATION.md) and
  [the OEM porting cheatsheet](docs/OEM_PORTING_CHEATSHEET.md) for boundaries
  and validation guidance.

## Roadmap

- **v0.1.0-alpha** — Initial analyzer, OTA inspection, synthetic fixtures,
  logcat triage, and starter overlay/FFI/HAL components.
- **Next** — Validate generated artifacts against real ROMs, make extraction
  and image workflows more robust, and add integration tests for supported
  Android environments.
- **Later** — Implement Android-facing service/translator adapters and publish
  repeatable device and image compatibility results.

## ملخص بالعربية

المشروع يجمع أدوات لفحص صور وملفات Android وملفات OTA، وإنشاء ROM تجريبي،
وتحليل سجلات الأعطال، وتجهيز ملفات overlay أولية. ما زال نموذجًا أوليًا؛
لا ينشئ صورة Waydroid كاملة، ولا يشغّل خدمات Binder أو محرك ترجمة ARM64 بنفسه.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for setup and contribution guidelines.
Compatibility reports and requests for missing HALs can be filed using the
templates under `.github/ISSUE_TEMPLATE/`.
