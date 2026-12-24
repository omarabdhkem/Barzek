# Contributing to android-oem-bridge

Thanks for helping. This project is an alpha proof of concept: it translates
a deliberately small ARM64 subset, and the most valuable contributions are
usually tests, honest documentation, and explicit errors, not more surface
area.

Please read [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) first. Report security
issues through [`SECURITY.md`](SECURITY.md), never in a public issue.

## Development setup

Requirements:

- Rust 1.85 or newer (edition 2024).
- A C compiler (`cc`) for the C11 ABI shim in `crates/proxy-bridge`.
- A Unix-like host (Linux or Android); `mmap`/`mprotect` are used.

Use the devcontainer (`.devcontainer/devcontainer.json`) if you want the Rust,
Java, and Android NDK toolchains in one image. Android cross-builds are
optional: `make cross-compile` skips them when the NDK is missing.

```sh
cargo build --workspace
cargo test --workspace
```

## The validation gate

Every change must pass all four commands from the workspace root before it is
reviewed:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench --no-run
```

CI runs the same gate on every pull request, plus a debug and a release build.
If a command cannot run in your environment, say which one and what you ran
instead in the pull request description. Do not mark a box you did not run.

Run the gate on the commit you are merging, not on an earlier one. A green CI
run does not replace reading the diff.

A passing run is only evidence if the test could have failed. An equality
assertion over zero-filled data passes even when the path skips its work, so a
test that guards behaviour needs deterministic non-zero input, an assertion
that the reference result is non-zero, and equality against an independently
computed value.

Benchmark numbers come from a real run in the same environment, with the
machine and toolchain recorded beside them. Never a number produced by
reasoning.

Note: CI pins clippy to the stable toolchain it runs, so a newer local toolchain may report lints the gate does not.

## Encoding fixtures

Fixture encodings are hand-typed, and a wrong constant is invisible to the test
suite: the interpreter and the translator both decode whatever constant they are
given, so they agree with each other and with the mistake. Every word in a
fixture body is checked against `llvm-mc` instead: it must disassemble to a real
instruction, that disassembly must assemble back to the same word, and the
fixture's comment must assemble to the same word.

```sh
make fixtures-check
```

It needs `llvm-mc` on `PATH` (LLVM 15 or newer). CI does not install `llvm-mc`,
so this is a local check: run it whenever you change fixtures and say in the
pull request that you did.

The assembler and the disassembler disagree on some system register names:
`ctr_el0` assembles to the `S3_0` form while `CTR_EL0` assembles to `S3_3`,
and the disassembler reads `0xd53b0020` as `CTR_EL0`. One direction is not a
check. When they disagree, trust the disassembly and the architecture manual,
and make the fixture comment match the encoding you actually use.


## What belongs here

The workspace is limited to `crates/translation-core` and
`crates/proxy-bridge`. The roadmap is
[issue #18, the v0.5 plan](https://github.com/omarabdhkem/android-oem-bridge/issues/18);
work that belongs to a later milestone should be discussed in an issue before
it becomes a pull request.

Out of scope until a milestone says otherwise: NEON/SVE, atomics, signals,
TLS, relocations, dependency resolution, JNI, ART integration, namespace
isolation, and any claim of production sandboxing.

Upstream projects (Berberis, Digitalis) are external references only. Do not
vendor, build, or link their code into this workspace.

## Rules for engine changes

These come from the v0.5 plan and apply to every change that touches
translation or execution:

1. **Interpreter first.** No instruction enters the translator without a
   differential test against the interpreter. If the interpreter does not
   implement it, implement it there first.
2. **Explicit failure.** An unsupported instruction is a `TranslationError`.
   Never a silent fallback, never a partial translation.
3. **Keep the invariants.** W^X executable memory, bounded execution steps,
   and guest memory that is virtual and never a host pointer.
4. **Contract notes.** If a change alters the ABI contract or its limits, add
   a line to `docs/NATIVE_BRIDGE_CONTRACT.md` in the same pull request.
5. **Claims follow code.** Every factual sentence added to `README.md`, `docs/`,
   or a doc comment is checked against code that actually exists. Models invent
   function names, allocation behaviour and call paths; this is the defect class
   that reaches `main` most often.

## Pull requests

- Branch from `main` (`feat/<slug>`, `fix/<slug>`, `docs/<slug>`,
  `chore/<slug>`). Never commit directly to `main`.
- Stage explicit paths. Never `git add -A`. Keep scratch files under `/tmp`,
  never in the repository tree; a `zz-*` file in the repository root means this
  rule was broken.
- Keep a pull request to one concern. Separate refactors from behavior
  changes.
- Use Conventional Commit subjects (`feat:`, `fix:`, `docs:`, `test:`,
  `chore:`, `perf:`); release notes are generated from them.
- Add or update tests for any behavior change. New public items need Rustdoc.
- Fill in the pull request template, including the validation gate.
- Merge with a merge commit, never a squash, and record the resulting `main`
  commit in the pull request.
- When a change falsifies a claim elsewhere (a README bullet, the repository
  description), fix it in the same piece of work rather than leaving a
  contradiction.
- If an AI agent wrote part of the change, say so and name the commands that
  were actually run. The rules in this file bind it too.

## Reporting bugs and requesting features

Use the issue templates. For anything compatibility-related, include the host
OS and architecture, the Rust version (`rustc --version`), the commit or
release you tested, the exact command, and the full error text from
`getError`. Do not attach proprietary firmware, personal data, or
credentials.

## Review

One maintainer reviews and merges. Expect a response within a week; a polite
ping on the pull request after that is fine. Reviews focus on correctness,
explicit failure paths, tests, and whether the documentation still matches
the code.

## Oracle check

The differential harness compares the interpreter with the translator, so a bug the two share stays hidden. `make oracle-check` closes that gap from the outside: the test `dump_fixtures_for_oracle_harness` writes every fixture case (body words, arguments, mapped guest memory, expected result) as JSON, `scripts/oracle-harness.py` builds a static aarch64 ELF per case, runs it under `qemu-aarch64-static`, and compares the guest's X0 with the expected value.

It needs `clang` with an aarch64 target, `lld`, `binutils-aarch64-linux-gnu` and `qemu-aarch64-static` (validated with 7.2.2). Run it whenever a fixture changes and before a release.

A disagreement is a finding: print all three states and stop. Never retry it until it passes.

What it cannot see: a case that reads a system register (`CTR_EL0`, `DCZID_EL0`) gets the emulator's own value, so it is reported as `ORACLE-VALUE` rather than a finding, and the fixture's expected value stays the interpreter's.
