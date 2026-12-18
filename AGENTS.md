# Multi-Agent Governance

## Tech Stack
- The project uses Rust (edition 2024, rust-version 1.85).
- Keep unsafe code minimal. In `crates/proxy-bridge`, document every unsafe block and its safety invariants.

## Validation Gate
- Before committing, every agent MUST run these commands from the workspace root:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `cargo bench --no-run`
- If a command cannot run, report the exact blocker and the closest validation performed.

## Workspace Boundaries
- Workspace members: `crates/translation-core` (Rust library: persistent code cache keyed by ELF digest, memory-mapped cache snapshots, x86_64 copy/CRC-32C primitives, and Criterion benchmarks) and `crates/proxy-bridge` (cdylib + rlib C-ABI callback prototype exporting `oem_bridge_*` symbols; the cdylib artifact is `libproxy_bridge.so`).
- The workspace does not contain an ARM64-to-x86_64 translator or an Android NativeBridge implementation. The v0.3.0-beta roadmap lists those as future targets.

## Git Protocol
- Never commit directly to `main`.
- Always create branches from `main` (for example `chore/<slug>` or `feat/<slug>`).

## Upstream

Berberis (Google AOSP) and Digitalis are external upstream projects. This
workspace does not build, link, or integrate them.
