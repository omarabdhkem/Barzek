<div align="center">

# 🌉 android-oem-bridge

**Run Dumped ARM64 OEM Android Skins (HyperOS, One UI, OxygenOS) Natively on x86_64 Systems**

[![Rust 2024](https://img.shields.io/badge/Rust-2024%20edition-orange?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue?style=for-the-badge)](LICENSE)
[![CI Build Status](https://img.shields.io/github/actions/workflow/status/omarabdhkem/android-oem-bridge/rust-ci.yml?branch=main&style=for-the-badge&label=CI%20build)](https://github.com/omarabdhkem/android-oem-bridge/actions/workflows/rust-ci.yml)
[![Target: ARM64 to x86_64](https://img.shields.io/badge/Target-ARM64%20%E2%86%92%20x86_64-6c5ce7?style=for-the-badge)](#architecture)
[![PRs Welcome](https://img.shields.io/badge/PRs-welcome-2ea44f?style=for-the-badge)](CONTRIBUTING.md)

[Architecture](#architecture) · [Workspace Crates](#workspace-crates) · [Quick Start](#quick-start) · [Roadmap](#roadmap) · [العربية](#arabic)

</div>

> **Project status:** an early-stage ROM analysis and integration toolkit. It
> generates reports and starter overlay files; it does not build a complete
> Android image, implement Binder HAL services, or provide an ARM64 translator.

## Architecture

Solid arrows show the workspace's data flow and the downstream runtime target.
Dashed arrows mark manual integration or external components; those steps are
not implemented by this repository.

```mermaid
graph LR
    A["📦 OEM OTA / ROM dump"] --> B["rom-fetcher<br/>inspect OTA · generate extraction script"]
    B --> C["Extracted ROM tree"]
    C --> D["rom-analyzer<br/>scan APKs · ELF · HALs · images"]
    D --> E["bridge-plan.json<br/>+ Markdown report"]
    E --> F["oem-runner<br/>prepare starter OverlayFS bundle"]
    F --> G["OverlayFS scripts<br/>properties · init declarations"]

    G -. "manual integration; not provided" .-> P["proxy-bridge (C-ABI prototype)<br/>+ hal-mocks (process-local stubs)"]
    P -. "not wired into Android" .-> X["External Digitalis / Berberis<br/>ARM64 native bridge / JIT"]
    X -. "requires compatible image build" .-> H["Custom x86_64 Android image"]
    H --> I["Waydroid"]
    I --> J["Mesa GPU stack"]

    classDef input fill:#eaf2ff,stroke:#367bf5,color:#14213d,stroke-width:2px;
    classDef tool fill:#e8fff3,stroke:#22a06b,color:#12372a,stroke-width:2px;
    classDef artifact fill:#fff5df,stroke:#e6a700,color:#3d2c00,stroke-width:2px;
    classDef external fill:#f4eaff,stroke:#8b5cf6,color:#271244,stroke-width:2px;
    classDef target fill:#e6f7ff,stroke:#1597bb,color:#073642,stroke-width:2px;
    class A input;
    class B,D,F tool;
    class C,E,G artifact;
    class P,X,H external;
    class I,J target;
```

## Workspace Crates

| Crate | Command | What it does |
| --- | --- | --- |
| 📥 `rom-fetcher` | `cargo run -p rom-fetcher -- inspect <OTA.zip>`<br/>`cargo run -p rom-fetcher -- extract-script <OTA.zip> --out-dir <DIR>` | Inspects OTA contents and partition sizes; generates a script to selectively extract UI partitions. Review the script before running it. |
| 🔬 `rom-analyzer` | `cargo run -p rom-analyzer -- --output-dir <DIR> <ROM_PATH>...` | Scans ROM trees, APKs, ELF files, HAL descriptors, and supported ext4/EROFS images; writes `bridge-plan.json` and `BRIDGE_REPORT.md`. |
| 🧩 `proxy-bridge` | `cargo build -p proxy-bridge` | Small Rust/C-ABI callback library. It is not JNI, `NativeBridgeItf`, or the Digitalis translator. |
| 🛠️ `hal-mocks` | `cargo test -p hal-mocks` | Process-local fingerprint, charging, and sensor stubs; it does not register Android Binder services. |
| 📱 `oem-runner` | `cargo run -p oem-runner -- prepare --rom-dir <DIR> --waydroid-dir <DIR> --out-dir <DIR> [--analysis <FILE>] [--dry-run]` | Generates starter OverlayFS scripts, synthesized properties, and Android init declarations for review and manual image integration. |
| 🩺 `logcat-doctor` | `cargo run -p logcat-doctor -- analyze <LOG_FILE>` | Groups supported OEM-porting failures and writes `fix-suggestions.json` in the current directory. |
| 🧪 `test-fixtures` | `cargo run -p test-fixtures --bin gen-mock-rom -- --oem hyperos --out-dir <DIR>` | Creates synthetic HyperOS, One UI, or OxygenOS ROM trees for tests and smoke runs. |

## Quick Start

Requires Rust 1.85 or newer and an existing Waydroid rootfs. The final step is a
dry run; replace the rootfs path if your installation uses a different location.

```bash
# 1. Build the workspace
cargo build --workspace

# 2. Generate a synthetic HyperOS ROM dump
cargo run -p test-fixtures --bin gen-mock-rom -- \
  --oem hyperos --out-dir /tmp/mock-rom

# 3. Analyze it and write the bridge plan and report
cargo run -p rom-analyzer -- \
  --output-dir /tmp/bridge-plan /tmp/mock-rom

# 4. Preview the starter overlay bundle (does not write bundle files)
cargo run -p oem-runner -- prepare \
  --rom-dir /tmp/mock-rom \
  --waydroid-dir /var/lib/waydroid/rootfs \
  --out-dir /tmp/oem-bundle \
  --analysis /tmp/bridge-plan/bridge-plan.json \
  --dry-run
```

For a real OTA, inspect it and generate a selective extraction script with
`rom-fetcher` first. Review and run that generated script yourself, then scan
the extracted tree. Remove `--dry-run` only after reviewing the generated
bundle; it is not an installable or flashable image.

<details>
<summary>Advanced: Waydroid integration notes</summary>

`oem-runner` outputs starter files only. Its init declarations refer to
`/system/bin/oem-hal-mock`, which this workspace does not build, and the
`hal-mocks` crate is not a Binder service. Likewise, `proxy-bridge` is a small
C-ABI library, not `NativeBridgeItf` or Digitalis.

ARM64 app support requires a compatible external Digitalis/Berberis build and
its dependencies to be integrated into a matching x86_64 Android image. Review
all generated files, build and validate the custom image, and follow the
[Waydroid integration guide](docs/WAYDROID_INTEGRATION.md) and
[OEM porting cheatsheet](docs/OEM_PORTING_CHEATSHEET.md). Do not copy
unverified files into a running container or treat the starter bundle as a
complete image.

</details>

## Roadmap

- **v0.1.0-alpha** — ROM analysis, OTA inspection, synthetic fixtures, logcat
  triage, and starter overlay/FFI/HAL components.
- **Next** — Validate generated artifacts against real ROMs; improve extraction
  and image workflows; add tests for supported Android environments.
- **Later** — Develop Android-facing service and translator adapters, then
  publish repeatable device and image compatibility results.

<a id="arabic"></a>

## نظرة عامة بالعربية

يوفّر المشروع أدوات لفحص حزم OTA وملفات ROM وتطبيقات APK ومكتبات ELF، وإنشاء
تقرير توافق وخطة تحليل، وتجهيز ملفات OverlayFS أولية، وتحليل سجلات Android.
يمكن استخدام ملفات ROM تجريبية لاختبار سير العمل.

المشروع في مرحلة أولية: لا ينشئ صورة Waydroid كاملة، ولا يوفّر خدمات Binder
أو مترجم ARM64 مثل Digitalis. يتطلب تشغيل تطبيقات ARM64 دمجًا يدويًا لمكوّنات
خارجية متوافقة داخل صورة Android مناسبة. راجع
[دليل تكامل Waydroid](docs/WAYDROID_INTEGRATION.md) قبل استخدام الملفات
المولّدة.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for setup and contribution guidelines.
Compatibility reports and requests for missing HALs can be filed using the
templates under `.github/ISSUE_TEMPLATE/`.
