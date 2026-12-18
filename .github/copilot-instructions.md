# Copilot Instructions

Follow the repository-wide multi-agent rules in [../AGENTS.md](../AGENTS.md). `AGENTS.md` is the canonical source for the Rust tech stack, validation gate, workspace boundaries, and Git protocol.

## Project scope

`android-oem-bridge` is a Rust workspace limited to the structure of an
ARM64-to-x86_64 translation engine and the Android NativeBridge interface.
Workspace members: `crates/translation-core` and `crates/proxy-bridge`.
The workspace does not implement a translator or a NativeBridge; the
v0.3.0-beta roadmap lists those as future targets.

## Upstream

Berberis (Google AOSP) and Digitalis are external upstream projects. This
workspace does not build or integrate them.
