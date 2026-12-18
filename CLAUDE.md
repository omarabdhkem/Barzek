# Multi-Agent Governance

## Tech Stack
- The project uses Rust.
- Keep unsafe code minimal. In `crates/proxy-bridge`, document every unsafe block and its safety invariants.

## Validation Gate
- Before committing, every agent MUST run these commands from the workspace root:
  - `cargo fmt --check`
  - `cargo clippy -- -D warnings`
  - `cargo test`

## Workspace Boundaries
- Core (`crates/proxy-bridge`, `crates/hal-mocks`): deep FFI, C-ABI, and AIDL/HIDL stubbing.
- Analyzer (`crates/rom-analyzer`, `scripts/`): ELF/APK parsing, HAL detection, and CLI reporting.
- Infrastructure (`.github/`, `docs/`): CI pipelines, templates, and documentation.

## Git Protocol
- Never commit directly to `main`.
- Always create branches formatted as `feat/<agent-name>-<feature>`.
