# The restructuring: two tracks, and what is out of the project

**This page records one scope decision and the structure that follows from it.** It is
the reference the release boundary cites for what is out of the project, and the place
the roadmap's two tracks are defined.

## 1. The decision: no vendor ROM, no vendor UI, no consumer

The owner set this aside: a vendor ROM, a vendor UI, and "running a vendor OS on a PC"
are not this project's subject. The engine and the general foundation that serves any
scenario are the subject.

What that means in practice, and it is narrower than it sounds:

- **Every milestone keeps its engine-side criterion.** Nothing in v1.1 was gated on a
  consumer, and nothing becomes so.
- **The Android-facing surface stays, as an interface.** `proxy-bridge` implements
  `NativeBridgeItf`, and the contract in
  [`NATIVE_BRIDGE_CONTRACT.md`](NATIVE_BRIDGE_CONTRACT.md) states what that interface
  does and what it refuses. That is a description of the engine's surface, not a product
  path.
- **No document claims a consumer.** Where a page used to describe the project as
  delivering something to Android, it now describes the interface and what it must do.
  A reader should not be able to tell from these documents that a consumer was ever
  planned, except where a decision record says it was set aside.
- **If that work happens, it happens in another project and cites this one.** The engine
  is the deliverable; the paper's payoff is a general translator with a measured blocker
  census, not a device.

## 2. The two tracks

The roadmap's milestones are one list, and they are two kinds of work that were being
ordered against each other. They are separated here, because they are ordered by
different things.

**The load path, ordered by dependency.** Each step is needed before the next can be
tested at all: M1 relocations (landed in `d70652b`), then M2 symbol binding, then M3
inter-function calls, then M5 thread-local storage, then M7 a real library runs
unmodified. Nothing here is ordered by how much it unlocks; it is ordered by what has to
exist before the next thing can run.

**The translation path, ordered by sole count.** Each step is a decoder or lowering gap,
and the order is the census's sole column from
[`COVERAGE.md`](COVERAGE.md) at the commit that carries the table: M3b the bitfield
family at 345, then M4 the syscall surface at 168, then the remaining families by their
sole counts. This is the track where the number decides the order, and the number is a
count of functions blocked by that cause and nothing else.

**M3's place in the beta is the depth criterion.** The call contract has to reach a
depth the corpus needs; that depth is fixed by the depth measurement, and the beta waits
for the measurement rather than shipping a contract whose depth was guessed. The
roadmap's M3 row is amended to state the criterion the measurement fixes, before the
beta is tagged. This is the same decision `RELEASE_BOUNDARY.md` records, stated here
because it is what puts M3 on the load path rather than in a track of its own.

## 3. The ISA-versus-ABI field on the cause rows

Every cause row in the census carries one of two fields, because the two kinds of work
have different costs and different proofs:

- **ISA** - a decoder or lowering gap. The instruction is expressible on both sides, and
  the work is to emit it: `SBFM` and its aliases, conditional select, the load and store
  families. Its proof is a differential fixture.
- **ABI** - the meaning is the operating system's contract, and no lowering bridges it:
  the syscall number, the argument registers, the result register, the numbering table,
  the structure layouts, and thread-local storage's models. Its proof is a comparison
  against `qemu-aarch64` on the same inputs.

The field exists because one cause is the exception that shows the line: the syscall
instruction is ISA and is lowered like any other instruction, while its meaning is ABI.
That is why M4's criterion needed a runtime component and no other decoder milestone
did.

## 4. What this page changes, and where

- [`ROADMAP.md`](ROADMAP.md): the paragraph that called Android the engine's first
  consumer now says the interface is one surface of the engine and this project does not
  ship a consumer. The two tracks above are the order the milestone list already implies;
  the page keeps its list and this page names the two orders.
- [`AUTONOMY.md`](AUTONOMY.md): the queue no longer names a consumer as the step after
  speed, and the open question about the Android milestone becomes a question about the
  interface's behaviour rather than about a consumer.
- [`research/paper.tex`](research/paper.tex): the discussion says the payoff is a general
  translator with a measured blocker census, and that a consumer belongs to another
  project that cites this one.
- [`RELEASE_BOUNDARY.md`](RELEASE_BOUNDARY.md): cites this page for the vendor-ROM
  exclusion, which is why this page lands before that one.
