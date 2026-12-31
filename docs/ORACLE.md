# A second oracle for the reference interpreter

**The method this page is about is differential testing, and the reference it
compares against is the interpreter used as a semantic oracle.** Those are the
field's words and this page uses them, because the second one carries the problem
inside it: an oracle that can be wrong in the same direction as the thing it checks
is not an outside check at all. [`GLOSSARY.md`](GLOSSARY.md) defines both terms; this
page is about the oracles that are not this codebase.

The differential harness compares the translator against the reference
interpreter. Both are ours. When the interpreter is wrong, the translator
inherits the same wrong answer, the two agree, and the harness goes green while
the emulator is broken. That is not hypothetical: on 2026-12-24 the CTR_EL0 and
DCZID_EL0 encodings were wrong in both the fixture and the decode table, every
test passed, and only `llvm-mc` disagreed. `scripts/check-encodings.py` now
guards the constants themselves, but it cannot say what an instruction *does*.
Nothing in the suite can, because the only thing that could disagree with the
interpreter is the interpreter.

An oracle has to be something that is not this codebase.

## What the two routes can see

### Route 1: qemu-aarch64 user-mode

Verified in this Codespace on 2026-12-24:

- `qemu-user-static` is installed; the binary is `qemu-aarch64-static`
  (Debian names the user-mode binary `-static`; `qemu-aarch64` does not exist
  here, and looking for it wastes an hour).
- `clang --target=aarch64-linux-gnu -nostdlib -static -fuse-ld=lld` produces a
  real `ELF 64-bit LSB executable, ARM aarch64, statically linked` once `lld`
  and `binutils-aarch64-linux-gnu` are installed. Without them the host `ld`
  fails with `unrecognised emulation mode: aarch64linux`, because the default
  linker is x86-only.
- `qemu-aarch64-static ./fixture` runs the ELF and returns the guest's exit
  status (`mov x0, #7` then `svc #0` exits 7).
- `qemu-aarch64-static -d cpu -D log ./fixture` writes the full register file
  (`PC`, `X00`..`X30`, `SP`, `PSTATE`) before every translation block;
  `-one-insn-per-tb` makes that one dump per instruction, which is exactly the
  post-instruction state the differential harness already compares.

- The `-d cpu` log format is not a stable interface. `qemu-aarch64-static
  --version` here reports `qemu-aarch64 version 7.2.22 (Debian 1:7.2+dfsg-7+deb12u18+b3)`; any harness that parses the log
  must pin that version, because a silent format change would read as a
  register mismatch.

So route 1 can compare full register state after a fixture body. It can compare
memory only if the fixture prints it: the guest's memory is the process's own,
and qemu's `-d` options do not dump it. A fixture harness that writes its
result region to stdout as hex, then exits with a status, is observable
identically under qemu and on hardware.

What it cannot see: it is still a model (TCG), so it validates the interpreter
against another implementation of the architecture, not against the
architecture. It also cannot run a body that we jump into from our own
trampoline: qemu user-mode needs a real ELF it can `exec`. Every fixture
becomes a generated standalone program with a `_start` that sets the argument
registers, runs the body, and reports state. The fixtures already carry exactly
that information (`code`, `arguments`, `memory`, `expected`), so the generator
is mechanical, but it is a small project rather than a flag.

Cost to maintain: one apt package set in the devcontainer, a fixture-to-ELF
generator, a runner that parses the `-d cpu` log, and a second expected-state
comparison. Runs locally in the Codespace today with no CI change.

### Route 2: real ARM64 hardware

GitHub's `ubuntu-24.04-arm` hosted runners execute the same fixture ELFs on a
real processor. This is the only oracle that is not another model of the
architecture: it settles faults, system registers and flag corner cases that
both models could get wrong the same way.

What it cannot see: nothing architectural, but it only runs when CI runs, so it
gives a per-pull-request answer rather than a local one, and it is a slower
loop. Availability and minute cost on the plan this repository uses are not yet
verified.

Cost to maintain: the same ELF harness route 1 needs, plus one workflow job.
Once the harness exists, hardware is nearly free to add, which is the argument
for building the harness first and choosing the machine second.

## Which to trust when they disagree

Hardware. It is the only route that is not a model. A disagreement is a
finding, never a flake: it is reported with the fixture, the encoding check
output, and the three observed states (interpreter, qemu, hardware), and the
instruction family stays marked unverified until it is resolved. No retry until
green.

## Recommendation

Build the shared ELF harness once, because both routes need the same artifact.
Run it under `qemu-aarch64-static` locally by default for fast feedback, and add
the same binaries to an `ubuntu-24.04-arm` job as the deeper periodic check.
Neither replaces the interpreter-versus-translator differential, which is what
catches lowering bugs; they catch the other class, the interpreter itself being
wrong.

## Building the caller

The oracle's other side is a freestanding aarch64 program that embeds the
committed fixture bytes and calls into them. `tests/fixtures/zlib` builds it as C
with `clang --target=aarch64-linux-gnu`; the `jrand48_r` leg builds it as Rust,
because the repository already installs the Rust toolchain and `rust-lld` links
an aarch64 ELF from the target's standard library plus `-nostdlib`:

```
rustup target add aarch64-unknown-linux-gnu
rustc --edition 2021 -O --target aarch64-unknown-linux-gnu -C panic=abort \
  -C linker=rust-lld -C link-arg=-nostdlib -C link-arg=-no-pie \
  -C relocation-model=static -o caller caller.rs
```

No cross gcc, no clang, and no package installation on the runner. A new oracle
should reach for this before reaching for clang out of habit. When the fixture is
more than one body and one of them calls another, place them at their object
offsets inside a single array and the `bl` between them resolves without a
relocation - `scripts/jrand48-oracle-caller.py` is the worked example.
