# Documentation Index

This directory contains the project documentation for `Barzek`.

## Documents

- [NativeBridge ABI Contract](./NATIVE_BRIDGE_CONTRACT.md): ABI-facing contract for the exported `NativeBridgeItf` surface, supported entry points, and safety/compatibility expectations.
- [Testing Guide](./TESTING.md): how to run validation gates, tests, and benchmarks for the workspace.
- [Relocations](./RELOCATIONS.md): the v1.1 M1 problem statement, the relocation types the loader applies, the ones it refuses, and how each is proved.
- [Symbol binding](./SYMBOLS.md): the v1.1 M2 problem statement, what resolving an import means, and what each refusal says.

## Scope

The workspace is a Rust proof-of-concept for translation/cache primitives and a NativeBridge-facing C ABI surface. For contribution rules and boundaries, see [`../CONTRIBUTING.md`](../CONTRIBUTING.md).
