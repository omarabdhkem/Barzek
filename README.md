<div align="center">

# 🌉 android-oem-bridge

**Rust workspace for the structure of an ARM64-to-x86_64 translation engine and the Android NativeBridge interface**

[![Rust 2024](https://img.shields.io/badge/Rust-2024%20edition-orange?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue?style=for-the-badge)](LICENSE)
[![CI Build Status](https://img.shields.io/github/actions/workflow/status/omarabdhkem/android-oem-bridge/rust-ci.yml?branch=main&style=for-the-badge&label=CI%20build)](https://github.com/omarabdhkem/android-oem-bridge/actions/workflows/rust-ci.yml)
[![PRs Welcome](https://img.shields.io/badge/PRs-welcome-2ea44f?style=for-the-badge)](CONTRIBUTING.md)

[Scope](#scope) · [Current State](#current-state) · [v0.3.0-beta Roadmap](#v030-beta-roadmap) · [Upstream Projects](#upstream-projects) · [Validation](#validation)

</div>

> **Identity and maturity:** `android-oem-bridge` is an early-alpha Rust
> workspace. It is **not** a complete ARM64-to-x86_64 translation engine,
> and it does **not** implement an Android `NativeBridge` interface. The
> repository currently holds building blocks only: a Rust library for
> translation cache and primitive work, and a C-ABI callback prototype.
> Nothing in this repository builds, links, or integrates the upstream
> translation projects.

## Scope

The workspace is deliberately limited to the structure of an
ARM64-to-x86_64 translation engine and the Android NativeBridge interface.
The workspace members are:

| Crate | Kind | Current implementation |
| --- | --- | --- |
| `crates/translation-core` | Rust library | Persistent code cache keyed by ELF digest, anonymous memory-mapped snapshots of validated payloads, and x86_64 copy/CRC-32C primitives. |
| `crates/proxy-bridge` | `cdylib` + `rlib` | C-ABI callback prototype exporting `oem_bridge_*` symbols. Building the crate emits the cdylib artifact `libproxy_bridge.so`. |

There are no other workspace members, no binary crates, and no alias
artifacts. There is no NativeBridge unit.

## Current State

### `crates/translation-core`

`translation-core` is a Rust library. It provides:

- A persistent code cache keyed by `ElfDigest` (SHA-256 of the ELF input),
  with backend identity bound into each cache file so cached output is not
  reused across incompatible backend builds.
- Cache lookups read and validate the cache file, then copy its payload into
  an anonymous memory mapping. The cache file itself is not memory-mapped, so
  lookups are not lazy file-backed loads.
- x86_64 copy and CRC-32C primitives, with portable fallbacks plus
  runtime-detected AVX2/SSE4.2 paths where available on x86 targets.

Its Criterion benchmarks measure the primitives and cache lookups, not
end-to-end translation:

```sh
cargo bench -p translation-core --bench translation_bench
```

It is not an engine: it does not perform instruction translation, JIT or
AOT code generation, SIMD translation, or Android `NativeBridge` work.

### `crates/proxy-bridge`

`proxy-bridge` is a C-ABI callback prototype. It exports:

- `oem_bridge_abi_version`
- `oem_bridge_backend_name`
- `oem_bridge_call_i64`
- `oem_bridge_status`

The crate is declared as `crate-type = ["cdylib", "rlib"]`, so building it
produces the cdylib artifact `libproxy_bridge.so`. `oem_bridge_call_i64`
forwards a host callback with a `u64` argument and an `i64` return.

It is not a NativeBridge implementation: it does not implement the
Android `NativeBridgeItf`, and it does not translate ARM64 code.

## v0.3.0-beta Roadmap

The following targets are **not** implemented. They are the acceptance
criteria for the next release; none of them is a current feature.

1. **NativeBridge contract** — specify and implement the Android
   `NativeBridge` interface (entry points, callbacks, and threading), with
   contract tests that pin the interface.
2. **Backend validation** — validate engine output against the external
   backend (Berberis/Digitalis) once that upstream integration exists.
3. **Translation correctness** — differential and behavioral tests for
   translated code paths.
4. **JIT/W^X and the code cache** — JIT code generation with W^X
   protection, plus the persistent translation cache.
5. **Measurement** — benchmark results and performance baselines for the
   engine, the cache, and the NativeBridge interface.

## Upstream Projects

This project is not a fork or reimplementation of the following projects.
They are separate open-source projects, and this workspace does not build
or integrate their code:

- **[Google AOSP Berberis](https://android.googlesource.com/platform/frameworks/libs/binary_translation/+/refs/heads/main/)** — AOSP's binary-translation framework.
- **[DigitalisX64](https://github.com/DigitalisX64/digitalis)** — An ARM64-to-x86_64 Android translation project built on Berberis.

The upstream integration is not present in this repository.

## Validation

Run these commands from the workspace root:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench --no-run
```

`cargo bench --no-run` compiles the Criterion benchmarks without running
them.

## Repository layout

- `Cargo.toml`, `Cargo.lock` — workspace manifest and lockfile.
- `crates/translation-core` — Rust library (cache and x86_64 primitives).
- `crates/proxy-bridge` — C-ABI callback prototype (`cdylib` + `rlib`).
- `.github/workflows/` — CI and release artifact workflows.
- `AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md` — governance and contribution rules.
- `.opencode/agents/rust-systems.md` — subagent guidance for Rust systems work.
- `.devcontainer/` — development container configuration.
- `LICENSE` — Apache-2.0.
