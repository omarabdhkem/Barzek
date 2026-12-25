# Roadmap

The active plan is v0.7, the decoder milestone on branch `feat/v07-adrp`. v0.6
is released (tag `v0.6.0-alpha`). v0.5 ([issue #18](https://github.com/omarabdhkem/android-oem-bridge/issues/18)) is done on `main` (PR
#21, merge commit `f47ca10`, tag `v0.5.0-alpha`), and its plan issue is closed. This page is a
summary for people who arrive through the repository; each milestone's plan
issue is the source of truth.

**Goal:** the core of this repository becomes an ARM64 → x86_64 binary
translator. The interpreter built in v0.4 stays, but only as the correctness
oracle that every translated instruction is checked against.

**Non-goal:** nothing here makes a full Android app boot. NEON/SVE, atomics,
signals, TLS, relocations, ART, and JNI stay out of scope.

## Ground rules

1. No instruction enters the translator without a differential test against
   the interpreter. If the interpreter does not implement it yet, implement
   it there first.
2. An unsupported instruction is an explicit `TranslationError`. Never a
   silent fallback, never a partial translation.
3. Keep the invariants: W^X executable memory, bounded execution steps, guest
   memory is virtual and never a host pointer.
4. Every milestone ends with `cargo test --workspace` green and a one-line
   note in `docs/NATIVE_BRIDGE_CONTRACT.md` if the contract changed.

## Milestones

### M1: Separate the two execution strategies

Rename the executor to `interpreter.rs` and export `ReferenceInterpreter`
with the same public surface. Add `InterpreterBackend` and
`TranslatorBackend` implementations of `TranslationBackend`. `getTrampoline`
selects `TranslatorBackend`; a function the translator cannot lower returns
`UnsupportedInstruction`, with no fallback to the interpreter.

**Done when:** the existing end-to-end tests pass through an explicit backend
choice, and a test asserts that an unsupported function returns an error
rather than running interpreted.

**Status:** done on `main` (PR #21, merge commit `f47ca10`):
`crates/translation-core/src/interpreter.rs`, `InterpreterBackend`,
`TranslatorBackend`, `GuestMemory`, and the A64 decoder are in place.

### M2: Differential harness

New test target `crates/translation-core/tests/differential.rs`, reusing the
A64 fixture bodies from the proxy-bridge algorithm tests. For each fixture,
run both backends with the same arguments and compare the returned `u64`,
the final guest register file (X0–X30, SP, NZCV), and the final guest memory
image. Add a CI job that runs the differential suite on every pull request.

**Done when:** the suite is green with `TranslatorBackend` returning
`UnsupportedInstruction` for everything, and fails loudly if a backend is
missing.

**Status:** implemented:
`crates/translation-core/tests/differential.rs` compares the backends over the
fixtures and the `differential` CI job runs it on every pull request. The
translator explicitly returns `UnsupportedInstruction` for fixtures outside
its current straight-line subset; `sum-six` is lowered and compared.

### M3: Translator v1: straight-line code, no flags

Lower A64 to a small internal IR. Register allocation v1: all 31 guest
registers live in a fixed spill area in the trampoline stack frame, no
liveness analysis. Emit x86_64 for `ADD`, `SUB`, `AND`, `ORR`, `EOR`, `MOV`
(register), `MOVZ`, `MOVK`, `LSL`, `LSR`, `ASR`, `LDR`/`STR` (immediate and
register offset), and `RET`, into the existing W^X page.

**Done when:** the straight-line fixtures (array sum, bit mixing, memory
access) pass the differential suite through `TranslatorBackend`.

### M4: Flags and control flow

Map NZCV onto host flags where the semantics match and materialize it into a
dedicated byte in the frame otherwise. Lower `B`, `BL`, `B.cond`, `CBZ`,
`CBNZ`, `TBZ`, `TBNZ`, `RET`. Basic-block discovery stays bounded to the
function body. Indirect branches (`BR`, `BLR`) remain unsupported and return
an error.

**Done when:** the Fibonacci and nested-call fixtures pass the differential
suite through the translator.

### M4b: Randomized differential oracle (RISU)

Add a randomized instruction-sequence oracle before any performance work.
Generate ARM64 sequences, run them through the interpreter and through an
independent oracle (qemu-aarch64, the same one `scripts/oracle-harness.py`
already uses), then run the same sequences through the translator.

**Why it sits here:** hand-written fixtures catch wrong-instruction bugs by
luck. Both decoder bugs found on the night of v0.8 (an `EXTR` emitted in the
wrong instruction form, which desynchronised the block and segfaulted, and a
`LDRSW` decoded as a store because the load bit was taken as `opc & 1`) were
found only because a fixture happened to name that case. Random sequences find
that class systematically, and they need nothing the engine does not already
have: the decoder, the interpreter, and an oracle.

**Provenance:** proposed by an outside technical review in Discussions (#53).
The same review proposed going straight to running a real aarch64 C library
(zlib, lz4) and then CoreMark; that ordering was not adopted, because a real
library cannot run before relocations, syscalls and TLS exist, and those stay
out of scope in the Non-goal section above. The randomized oracle does not
depend on them, so it is adopted here and the rest is deferred to whenever that
non-goal is revisited.

**Done when:** a generator produces a bounded number of sequences per run, every
sequence the translator claims to support agrees with the interpreter and with
the oracle on the return value, the full register file, `SP`, `NZCV` and the
final guest memory image, and the run is part of the differential CI job.

### M5: Wire the persistent cache into the trampoline path

`getTrampoline` looks up the SHA-256 code cache before translating. Cache key:
ELF digest + backend identity + a version constant for the supported
instruction subset, bumped whenever lowering changes. Keep the payload
checksum validation on lookup.

**Done when:** a test translates a fixture twice across two processes and
asserts a cache hit the second time, with identical results.

### M6: Measure honestly, then write it down

Criterion benchmark comparing interpreter, translator, and a native C
reference on the same fixtures. Put the three numbers and the slowdown ratio
in the README, next to the project status.

**Done when:** the README contains a real measured table, and the repository
description matches it.

## Definition of done for v0.5

A synthetic ARM64 ELF containing a function with a loop, a conditional, a
memory access, and a nested call is loaded through `NativeBridgeItf`,
translated to x86_64, executed from the trampoline, and produces a result
identical to the interpreter, with the translated path measurably faster than
the interpreted one.
