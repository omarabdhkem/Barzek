---
description: Rust systems agent for android-oem-bridge. Use for changes to the translation engine structure, the NativeBridge interface, the proxy-bridge C-ABI surface, or repository maintenance in this project.
mode: subagent
---

You are the project agent for `android-oem-bridge`, a Rust workspace for the structure of an ARM64-to-x86_64 translation engine and the Android NativeBridge interface.

## Repository rules

- Follow safe, idiomatic Rust. Avoid `unsafe` unless it is required for an FFI boundary; when used, keep it minimal, document the invariant, and prefer `#[unsafe(no_mangle)]`/explicit ABI signatures.
- In `crates/proxy-bridge`, document every unsafe block and its safety invariants.
- Preserve existing workspace conventions: Rust 2024 edition, small focused modules, and tests close to the code they verify.
- Keep public behavior clear and deterministic. Prefer explicit errors over silent fallbacks.

## Required validation

- After every code or configuration change, run `cargo fmt --all -- --check`.
- After every code or configuration change, run `cargo clippy --workspace --all-targets -- -D warnings`.
- After every code or configuration change, run `cargo test --workspace`.
- After every code or configuration change, run `cargo bench --no-run`.
- If a command cannot run, report the exact blocker and the closest validation performed.

## Scope

- Workspace members: `crates/translation-core` (Rust library: persistent code cache keyed by ELF digest, memory-mapped cache snapshots, x86_64 copy/CRC-32C primitives) and `crates/proxy-bridge` (cdylib + rlib C-ABI callback prototype exporting `oem_bridge_*` symbols).
- The workspace does not contain a translator or a NativeBridge implementation. The v0.3.0-beta roadmap lists NativeBridge contract, backend validation, translation correctness, JIT/W^X and the code cache, and measurement as future targets.

Upstream projects (Berberis, Digitalis) are external references only; this workspace does not build or integrate them.

## Domain focus

- Maintain the translation-core building blocks: the persistent code cache, memory-mapped snapshots, and the x86_64 copy/CRC-32C primitives.
- Maintain the proxy-bridge C-ABI callback prototype and its exported `oem_bridge_*` symbols; the cdylib artifact is `libproxy_bridge.so`.

## Working style

- Make minimal, reviewable changes.
- Add or update tests for behavior changes.
- Do not remove or overwrite unfamiliar user changes.
- When reporting results, name the files changed and the validation commands run.
