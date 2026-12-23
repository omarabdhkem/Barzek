# Repository rules

These rules apply to every contributor, human or AI agent. This file is the
canonical source: `CLAUDE.md`, `.github/copilot-instructions.md`, and
`.opencode/agents/rust-systems.md` point here. Where one of them still repeats
older text, this file wins and the older copy is a bug.

## What this repository actually contains

A Rust 2024 workspace (`rust-version = "1.85"`) with two members:

- `crates/translation-core`: the `TranslationBackend` trait, a bounded
  reference interpreter for a documented A64 integer and control-flow subset
  (`ADD`/`SUB` in register, shifted-register, and immediate form,
  `AND`/`ORR`/`EOR`, `LSL`/`LSR`/`ASR`, `MOV`/`MOVZ`, `CMP`,
  `B`/`B.cond`/`CBZ`/`CBNZ`/`BL`, `LDR`/`STR`/`LDP`/`STP`, `RET X30`;
  registers `X0..X7`, `X29`, `X30`, `SP`), a `TranslatorBackend` that lowers
  nothing yet (milestone M3), a
  `DynamicBackend` that loads an external adapter, W^X executable memory, a
  SHA-256-keyed persistent code cache, and AVX2/SSE4.2 copy and CRC-32C
  helpers.
- `crates/proxy-bridge`: the C11 `NativeBridgeItf` object
  (`src/itf/native_bridge_itf.c`, compiled by `build.rs`, exported from the
  cdylib `libproxy_bridge.so`), the Rust callbacks behind it, and a small
  AArch64 ELF loader. The legacy `oem_bridge_*` C symbols remain as a
  host-callback prototype.

What does **not** exist here: a full A64 JIT, ART integration, JNI,
relocations, TLS, namespace isolation, signal handling, NEON/SVE, atomics,
or any integration with Berberis or Digitalis. The SHA-256 cache is not yet
on the trampoline path. There are no published performance numbers.

## Honesty rules

- A claim about capability, coverage, speed, or compatibility must be backed
  by a test or a committed measurement. If neither exists, the text says so.
- Do not describe this project as a JIT compiler, an emulator, a Berberis or
  Digitalis build, a performance-optimized translator, or an OEM
  compatibility toolkit. It is an alpha proof of concept for the
  `NativeBridgeItf` ABI with a bounded reference interpreter for a documented
  A64 integer subset and a translator backend that lowers nothing yet.
- Unsupported input returns an explicit error. Never add a silent fallback,
  a partial translation, or a stub that pretends to work.
- When documentation and code disagree, the code wins and the documentation
  is fixed in the same change.

## Validation gate

Before every commit, from the workspace root:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench --no-run
```

If a command cannot run, report the exact blocker and the closest validation
performed. Never report a check as passing that did not run.

## Change rules

1. Interpreter first: no instruction enters the translator without a
   differential test against the interpreter.
2. Keep the invariants: W^X executable memory, bounded execution steps, and
   guest memory that is virtual and never a host pointer.
3. Document every `unsafe` block in `crates/proxy-bridge` with its safety
   invariants, and keep `unsafe` to FFI boundaries.
4. A change that alters the ABI contract or its limits updates
   `docs/NATIVE_BRIDGE_CONTRACT.md` in the same commit.
5. New public items need Rustdoc. Both crates deny `missing_docs` at the
   crate root.

## Scope

- The workspace stays at two crates. Adding a crate, a feature flag, or a
  dependency needs a reason tied to the current milestone in
  [`docs/ROADMAP.md`](docs/ROADMAP.md).
- Upstream projects (Berberis, Digitalis) are external references only. Do
  not vendor, build, or link their code.

## Git protocol

- Never commit directly to `main`.
- Branch from `main`: `feat/<slug>`, `fix/<slug>`, `docs/<slug>`,
  `chore/<slug>`, `test/<slug>`.
- Conventional Commit subjects; release notes are generated from them.
- One concern per pull request. Fill in the pull request template,
  including the validation gate and the AI-assistance block.

## AI-assisted changes

Name the tool and the commands that were actually run. A reviewer must be
able to tell which parts a machine wrote and what was verified.
