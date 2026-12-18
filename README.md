<div align="center">

# 🌉 android-oem-bridge

**Analyze ARM64 OEM Android ROMs and prepare compatibility artifacts for x86_64 Android images**

[![Rust 2024](https://img.shields.io/badge/Rust-2024%20edition-orange?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue?style=for-the-badge)](LICENSE)
[![CI Build Status](https://img.shields.io/github/actions/workflow/status/omarabdhkem/android-oem-bridge/rust-ci.yml?branch=main&style=for-the-badge&label=CI%20build)](https://github.com/omarabdhkem/android-oem-bridge/actions/workflows/rust-ci.yml)
[![Target: ARM64 to x86_64](https://img.shields.io/badge/Target-ARM64%20%E2%86%92%20x86_64-6c5ce7?style=for-the-badge)](#current-scope-and-limitations)
[![PRs Welcome](https://img.shields.io/badge/PRs-welcome-2ea44f?style=for-the-badge)](CONTRIBUTING.md)

[Architecture](#architecture) · [Component Status](#component-status) · [Quick Start](#quick-start) · [Upstream Projects](#upstream-projects-and-credits) · [العربية](#arabic)

</div>

> **Identity and maturity:** `android-oem-bridge` is an early-alpha Rust OEM
> ROM analysis and compatibility toolkit. It is **not a standalone full-system
> emulator** and was not built from scratch as an emulator or translator. It
> does **not** implement an ARM64-to-x86_64 binary translation engine. This
> repository does not bundle, fork, or currently integrate Google's Berberis
> or Digitalis. Those are external projects and possible integration
> targets—not capabilities provided by this workspace.

The workspace provides useful ROM/OTA analysis, synthetic fixtures, logcat
triage, and a starter OverlayFS bundle generator. Its `proxy-bridge` and
`hal-mocks` crates are prototypes, not an Android NativeBridge implementation
or Binder services. The intended broader goal is to help investigate OEM
compatibility in x86_64 Android images that may use a separately integrated
ARM64 translation runtime.

## Architecture

Solid arrows show tools and artifacts implemented in this workspace. Dashed
arrows represent manual integration or external projects; they are not
implemented by this repository.

```mermaid
graph LR
    A["📦 OEM OTA / ROM dump"] --> B["rom-fetcher<br/>inspect OTA · generate extraction script"]
    B --> C["Extracted ROM tree"]
    C --> D["rom-analyzer<br/>scan APKs · ELF · HALs · images"]
    D --> E["bridge-plan.json<br/>+ Markdown report"]
    E --> F["oem-runner<br/>prepare starter OverlayFS bundle"]
    F --> G["OverlayFS scripts<br/>properties · init declarations"]

    L["logcat"] --> M["logcat-doctor"] --> N["fix-suggestions.json"]
    T["test-fixtures"] -. "synthetic input for testing" .-> C

    G -. "manual image integration" .-> H["Custom x86_64 Android image"]
    P["proxy-bridge<br/>C-ABI callback prototype"] -. "not NativeBridgeItf" .-> H
    Q["hal-mocks<br/>process-local Rust registry"] -. "not Android Binder" .-> H
    R["External Berberis / Digitalis<br/>NativeBridge runtime"] -. "separate image integration" .-> H
    H --> I["Waydroid container"]
    I --> J["Host graphics stack (e.g. Mesa)"]

    classDef input fill:#eaf2ff,stroke:#367bf5,color:#14213d,stroke-width:2px;
    classDef tool fill:#e8fff3,stroke:#22a06b,color:#12372a,stroke-width:2px;
    classDef artifact fill:#fff5df,stroke:#e6a700,color:#3d2c00,stroke-width:2px;
    classDef external fill:#f4eaff,stroke:#8b5cf6,color:#271244,stroke-width:2px;
    classDef target fill:#e6f7ff,stroke:#1597bb,color:#073642,stroke-width:2px;
    class A,L input;
    class B,D,F,M,T tool;
    class C,E,G,N artifact;
    class P,Q,R,H external;
    class I,J target;
```

## Component Status

Status describes the current implementation in this repository, not the
readiness of an end-to-end OEM Android port.

The `external/digitalis` submodule pins Digitalis's Android 16 integration
repository. Digitalis is built as part of a compatible AOSP product using its
own `repo` manifest and build process; this Cargo workspace does not compile
Digitalis or provide its NativeBridge callbacks. `translation-core` provides
an ELF-SHA-256 keyed persistent cache for backend output, memory-mapped
snapshots, and x86_64 copy/CRC-32C primitives; it is not an ARM64 instruction
translator. Its Criterion benchmarks measure those primitives and cache
lookups, not end-to-end translation speed. Run them with
`cargo bench -p translation-core --bench translation_bench`.

| Component | Status | Current implementation |
| --- | --- | --- |
| `rom-fetcher` | 🟢 Working / Alpha-ready | Inspects supported OTA ZIP layouts and generates selective extraction scripts. It does not itself extract every OTA format. |
| `rom-analyzer` | 🟢 Working / Alpha-ready | Scans ROM trees, APKs, ELF files, HAL descriptors, and supported ext4/EROFS images; writes a bridge plan and Markdown report. |
| `logcat-doctor` | 🟢 Working / Alpha-ready | Recognizes supported logcat failure signatures and writes `fix-suggestions.json`. |
| `test-fixtures` | 🟢 Working / Alpha-ready | Generates synthetic HyperOS, One UI, and OxygenOS-style ROM trees for tests; these are fixtures, not OEM ROM dumps. |
| `oem-runner` | 🟢 Working / Alpha-ready (generator only) | Generates starter OverlayFS scripts, properties, and init declarations. It does not build, install, or boot an Android image. |
| `proxy-bridge` | 🟡 Experimental prototype | Exposes a small C-ABI callback surface and a backend-name string. It does not implement Android `NativeBridgeItf`, Digitalis/Berberis integration, translation, JIT, or AOT. |
| `translation-core` | 🟡 Experimental prototype | Provides an ELF-SHA-256 keyed persistent cache for backend output and x86_64 copy/CRC-32C primitives. It does not implement instruction translation, JIT/AOT code generation, or Android's NativeBridge ABI. |
| `hal-mocks` | 🟡 Experimental prototype | Provides a process-local Rust registry and basic mock responses. It is not a Binder daemon and does not register services with Android `ServiceManager`. |

### Current Scope and Limitations

- This repository is a toolkit, not a standalone full-system emulator; it does
  not boot Android or OEM skins on its own.
- The workspace does not contain an ARM64-to-x86_64 translator or implement
  AOT/JIT code generation, SIMD translation/vectorization, or graphics
  trampolines. `translation-core` provides a generic persistent cache and
  low-level x86_64 copy/CRC-32C primitives, not an integrated translation
  runtime.
- Berberis and Digitalis are external projects, not built or linked into this
  Cargo workspace. The `external/digitalis` submodule pins Digitalis's
  Android 16 integration repository; using its runtime still requires a
  compatible Android image build.
- `hal-mocks` is not a Binder service. Real OEM clients may need correctly
  implemented and registered AIDL/HIDL services; the workspace does not provide
  those.
- Full boot and operation of heavy commercial skins such as HyperOS or One UI
  on Waydroid have **not been demonstrated or validated by this project**.
  Compatibility remains experimental and may require additional OEM HAL work,
  graphics integration, and native-bridge trampolines outside this repository.
- `oem-runner` output is a starter bundle for review and manual integration,
  not a flashable image or a safe-to-apply live-system overlay.

## Workspace Crates

| Crate | Example command | Purpose |
| --- | --- | --- |
| 📥 `rom-fetcher` | `cargo run -p rom-fetcher -- inspect <OTA.zip>` | Inspect OTA contents and partition sizes. Use `extract-script <OTA.zip> --out-dir <DIR>` to generate an extraction script. |
| 🔬 `rom-analyzer` | `cargo run -p rom-analyzer -- --output-dir <DIR> <ROM_PATH>...` | Scan ROM artifacts and write `bridge-plan.json` and `BRIDGE_REPORT.md`. |
| 🩺 `logcat-doctor` | `cargo run -p logcat-doctor -- analyze <LOG_FILE>` | Analyze supported logcat signatures; writes `fix-suggestions.json` in the current directory. |
| 🧪 `test-fixtures` | `cargo run -p test-fixtures --bin gen-mock-rom -- --oem hyperos --out-dir <DIR>` | Generate a synthetic ROM tree. The `--oem` option also accepts `oneui` and `oxygenos`. |
| 📱 `oem-runner` | `cargo run -p oem-runner -- prepare --rom-dir <DIR> --waydroid-dir <DIR> --out-dir <DIR> [--analysis <FILE>] [--dry-run]` | Generate a starter overlay bundle. Review all output before manual use. |
| 🧩 `proxy-bridge` | `cargo build -p proxy-bridge` | Build the C-ABI callback prototype; this does not produce a NativeBridge engine. |
| 🧮 `translation-core` | `cargo bench -p translation-core --bench translation_bench` | Benchmark cache lookups and x86_64 copy/CRC-32C primitives; this does not measure end-to-end translation. |
| 🛠️ `hal-mocks` | `cargo test -p hal-mocks` | Exercise process-local mock stubs; this does not build a Binder daemon. |

## Quick Start

Requires Rust 1.85 or newer. This sample uses a synthetic ROM and previews the
overlay bundle without writing bundle files. Replace the Waydroid path with an
existing rootfs on your system.

```bash
# 1. Build the Rust workspace
cargo build --workspace

# 2. Generate a synthetic ROM fixture
cargo run -p test-fixtures --bin gen-mock-rom -- \
  --oem hyperos --out-dir /tmp/mock-rom

# 3. Analyze the fixture and write a bridge plan
cargo run -p rom-analyzer -- \
  --output-dir /tmp/bridge-plan /tmp/mock-rom

# 4. Preview starter overlay files (no bundle files are written)
cargo run -p oem-runner -- prepare \
  --rom-dir /tmp/mock-rom \
  --waydroid-dir /var/lib/waydroid/rootfs \
  --out-dir /tmp/oem-bundle \
  --analysis /tmp/bridge-plan/bridge-plan.json \
  --dry-run
```

For a real OTA, inspect it and generate a selective extraction script with
`rom-fetcher`, review the script, and run it using the required external OTA
tools. The resulting overlay bundle still requires review and manual Android
image integration; the commands above do not enable ARM64 execution.

<details>
<summary>Advanced: Waydroid integration notes</summary>

Waydroid runs an Android system image in a Linux container; it is not itself an
ARM-to-x86 translator. The generated `oem-runner` files are not a complete
image. Its init declarations refer to `/system/bin/oem-hal-mock`, which this
workspace does not build. The `hal-mocks` crate is process-local and cannot
satisfy Android Binder clients.

ARM64 application support requires a compatible external native-bridge runtime
and its dependencies to be integrated into a matching x86_64 Android image.
The [Waydroid integration guide](docs/WAYDROID_INTEGRATION.md) describes the
manual process and its constraints. Review all generated files; do not copy
unverified files into a running container or treat the starter bundle as a
complete image.

</details>

## Upstream Projects and Credits

This project is not a fork or reimplementation of the following projects, and
the current workspace does not bundle or integrate their runtime code. They
are separate open-source projects relevant to the broader compatibility goal:

- **[Google AOSP Berberis](https://android.googlesource.com/platform/frameworks/libs/binary_translation/+/refs/heads/main/)** — AOSP's binary-translation framework; its upstream open backend is RISC-V-to-x86_64. This repository provides no Berberis translator or code changes to it.
- **[DigitalisX64](https://github.com/DigitalisX64/digitalis)** — An open ARM64-to-x86_64 Android translation project built on Berberis. It is a separate project and possible image integration target; this workspace does not build its binaries or implement its runtime.
- **[Waydroid](https://waydro.id/)** — Runs Android in a Linux container. It is a possible environment for a compatible custom Android image, not an emulator or translator supplied by this repository.

The current contribution of `android-oem-bridge` is the Rust-based ROM and OTA
tooling, diagnostics, fixture generation, and starter overlay artifacts
described above. The `proxy-bridge` and `hal-mocks` prototypes are not
performance extensions to Berberis or Digitalis.

## Roadmap

- **Current alpha** — ROM analysis, OTA inspection, synthetic fixtures, logcat
  triage, and starter overlay/FFI/HAL components.
- **Next** — Validate generated artifacts against real ROMs; improve extraction
  and image workflows; add tests for supported Android environments.
- **Later / exploratory** — Investigate Android-facing service and
  native-bridge integration, then publish repeatable compatibility results.
  Integrated translation caching, SIMD translation optimization, and graphics
  trampolines are not current workspace features.

<a id="arabic"></a>

## نظرة عامة صادقة بالعربية

`android-oem-bridge` مجموعة أدوات أولية مكتوبة بلغة Rust لتحليل ملفات ROM
وحزم OTA وتطبيقات APK ومكتبات ELF، وإنشاء تقارير التوافق، وفحص بعض سجلات
الأعطال، وتجهيز ملفات OverlayFS مبدئية. كما توفّر أدوات لإنشاء ROM تجريبي
للاختبارات.

المشروع **ليس محاكيًا كاملًا مستقلًا**، ولم يُبنَ من الصفر كمحاكي أو محرّك
ترجمة. ولا يحتوي حاليًا على محرّك ترجمة
ثنائيات ARM64 إلى x86_64، ولا يشغّل واجهات Android Binder. مشروعَا Berberis
من Google AOSP وDigitalisX64 مشروعان خارجيان؛ يوفّر Berberis إطار الترجمة
في AOSP، بينما يضيف Digitalis دعم ARM64 مبنيًا عليه. لا يضمّ هذا المستودع أيًا
منهما ولا يدمج شيفرتهما حاليًا. كذلك فإن `proxy-bridge` نموذج أولي لواجهة C، و
`hal-mocks` سجلّ Rust محلي للعملية، وليس أيّ منهما تنفيذًا لـ NativeBridge
أو خدمة Binder.

لم يثبت هذا المشروع إقلاع أو تشغيل واجهات HyperOS أو One UI الكاملة على
Waydroid. ما زال التوافق تجريبيًا وقد يتطلب تنفيذ خدمات OEM ودمج الرسوميات
ومكوّنات ترجمة خارجية متوافقة. لا يوفّر المستودع حاليًا تخزينًا دائمًا
لشيفرة AOT/JIT أو تحسينات AVX2/SIMD أو graphics trampolines. ملفات
`oem-runner` مبدئية وتتطلب مراجعة ودمجًا يدويًا داخل صورة Android مناسبة؛
وليست صورة قابلة للتثبيت.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for setup and contribution guidelines.
Compatibility reports and requests for missing HALs can be filed using the
templates under `.github/ISSUE_TEMPLATE/`.
