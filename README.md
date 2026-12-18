# android-oem-bridge

[![Rust](https://img.shields.io/badge/Rust-2024%20edition-orange?logo=rust)](https://www.rust-lang.org/)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Architecture](https://img.shields.io/badge/Architecture-ARM64%20%E2%86%92%20x86__64-purple)](#)

An open-source compatibility toolkit for inspecting Android OEM images and
providing starter components for translated libraries and missing hardware
services. The target environment is x86_64 Linux/Android with ARM64 OEM
components alongside translation projects such as Digitalis and Berberis.

## Workspace

| Crate | Purpose |
| --- | --- |
| `rom-analyzer` | CLI that scans extracted files and APK native libraries, identifies ELF architectures and dependencies, and reports unresolved Xiaomi, OPPO, and Samsung OEM HAL libraries. |
| `proxy-bridge` | `cdylib`/Rust library exposing a small C ABI for version, backend identification, and callback forwarding. |
| `hal-mocks` | A small service registry with fingerprint, fast-charge, and custom-sensor stub implementations. |
| `logcat-doctor` | CLI that diagnoses common OEM-porting crashes in Android logcat output and writes `fix-suggestions.json`. |
| `oem-runner` | Generates a Waydroid overlay bundle with mount scripts, synthesized properties, and init service declarations. |
| `test-fixtures` | `gen-mock-rom` CLI and library that generate synthetic ARM64 HyperOS, OxygenOS, and One UI ROM layouts for analyzer and end-to-end smoke tests. |
| `rom-fetcher` | CLI that inspects OEM OTA `.zip` packages and generates selective shell scripts for extracting only UI partitions (`system`, `system_ext`, `product`). |

The analyzer works on extracted ROM directories, individual ELF files, and APK
files. It is an initial compatibility aid, not a replacement for Android's
package manager, linker, or AIDL/HIDL runtime.

## Architecture

```text
 Extracted ROM / APKs
          |
          v
   +--------------+      ELF metadata and missing OEM HAL report
   | rom-analyzer | ---------------------------------------------+
   +--------------+                                              |
                                                                 v
 ARM64 OEM libraries  ---> Digitalis / Berberis ---> x86_64 host libraries
          |                                                      ^
          +-------------------- C ABI ---------------------------+
                                                                 |
 OEM SystemUI / clients ---> hal-mocks (fingerprint, charging, sensors)
```

## Quick start

```sh
cargo build --workspace
cargo test --workspace
cargo run -p rom-analyzer -- /path/to/extracted/rom /path/to/app.apk
cargo run -p logcat-doctor -- analyze /path/to/logcat.txt
cargo run -p test-fixtures --bin gen-mock-rom -- --oem hyperos --out-dir /tmp/mock-rom
cargo run -p rom-analyzer -- --output-dir /tmp/bridge-plan /tmp/mock-rom
cargo run -p oem-runner -- prepare --rom-dir /tmp/mock-rom --waydroid-dir /path/to/waydroid --out-dir /tmp/oem-bundle --dry-run
cargo run -p rom-fetcher -- inspect /path/to/ota.zip
cargo run -p rom-fetcher -- extract-script /path/to/ota.zip --out-dir /tmp/ui-rom
./scripts/e2e_smoke_test.sh
```

The analyzer reports ELF `DT_NEEDED` dependencies and flags OEM-named libraries
that are not present in the scanned inputs. For Android cross-compilation, see
`make cross-compile`; this requires the Android NDK (provided by the
[development container](.devcontainer/devcontainer.json)).

`logcat-doctor` scans a raw `adb logcat` text file for missing native libraries
or C-ABI symbols, unavailable OEM hardware services, `SIGILL` instruction
offsets, and missing OEM framework APIs. It prints a terminal summary and
creates `fix-suggestions.json` in the current directory.

## Roadmap

- **v0.1** — Workspace, ELF/APK analyzer, starter C-ABI bridge, and mock service registry.
- **v0.2** — Improve Android image extraction workflows and architecture/dependency reporting.
- **v0.3** — Expand OEM HAL compatibility reports and configurable mock behaviors.
- **v0.5** — Integrate translation-runtime adapters and end-to-end compatibility tests.
- **v1.0** — Stable interfaces, documented device coverage, and repeatable validation suite.

## ملخص بالعربية

يهدف **android-oem-bridge** إلى تحليل ملفات Android الخاصة بالشركات المصنّعة
وتسهيل تشغيل مكوّنات ARM64 على بيئات Linux/Android بمعمارية x86_64. يتضمن
المستودع أداة لتحليل ملفات ELF واعتماديات APK، وواجهة C أولية، وخدمات HAL وهمية.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for setup, testing, and contribution
guidelines. Compatibility reports and requests for missing HALs can be filed
with the templates under `.github/ISSUE_TEMPLATE/`.
