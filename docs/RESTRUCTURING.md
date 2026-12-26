# The restructuring: two tracks, and what is out of the project

**This page records one scope decision and the structure that follows from it.** It is
the reference the release boundary cites for what is out of the project, and the place
the roadmap's two tracks are defined.

## 1. The decision: no vendor ROM, no vendor UI, no consumer

The owner set this aside: a vendor ROM, a vendor UI, and "running a vendor OS on a PC"
are not this project's subject. The engine and the general foundation that serves any
scenario are the subject. The ruling is recorded as a comment on the scoreboard issue,
[#87](https://github.com/omarabdhkem/Barzek/issues/87#issuecomment-8084656010), and this
page is the document that carries it.

What that means in practice, and it is narrower than it sounds:

- **Every milestone keeps its engine-side criterion.** Nothing in v1.1 was gated on a
  consumer, and nothing becomes so.
- **The Android-facing surface stays, as an interface.** `proxy-bridge` implements
  `NativeBridgeItf`, and the contract in
  [`NATIVE_BRIDGE_CONTRACT.md`](NATIVE_BRIDGE_CONTRACT.md) states what that interface
  does and what it refuses. That is a description of the engine's surface, not a product
  path.
- **No document claims a consumer.** The roadmap's row and its capability gate are the
  interface and what it must do, not a path to a device. A page that still names a
  consumer as a row, a gate or a queue step is a defect against this section, and it is
  fixed by renaming the row to the interface - not by restoring the claim here. The pages
  that still do at the time of writing are `AUTONOMY.md`'s queue, `CRITERIA.md`'s M1 note
  and `TESTING.md`'s introduction; each is renamed in a change of its own, and this
  section is the standard that change is measured against. A statement of the engine's
  relation to a consumer - "Android is the first consumer of the engine, not its
  definition" - is not a claim of this kind and stays.
- **If that work happens, it happens in another project and cites this one.** The engine
  is the deliverable; the paper's payoff is a general translator with a measured blocker
  census, not a device.

## 2. The two tracks

The roadmap's milestones are one list, and they are two kinds of work that were being
ordered against each other. They are separated here, because they are ordered by
different things. Every milestone in the release is accounted for below: on one of the
two tracks, or outside both with its own ordering.

**The load path, ordered by dependency.** Each step is needed before the next can be
tested at all: M1 relocations (landed in `d70652b`), then M2 symbol binding, then M3
inter-function calls, then M5 thread-local storage, then M5b ifunc resolvers, then M7 a
real library runs unmodified. Nothing here is ordered by how much it unlocks; it is
ordered by what has to exist before the next thing can run.

M5b is on this track and not beside M5 for a reason the corpus fixes: every library in
the pinned corpus imports from libc, libc carries two `IRELATIVE` fixups, and the beta's
gate names a library that loads. It comes after M5 because the resolver is translated
code and needs the TLS model, and before M6b because nothing loads until it lands.

**The translation path, ordered by sole count.** Each step is a decoder or lowering gap,
and the order is the census's sole column from
[`COVERAGE.md`](COVERAGE.md) at the commit that carries the table: M3b the bitfield
family at 345, then M4 the syscall surface at 168, then the remaining families by their
sole counts. This is the track where the number decides the order, and the number is a
count of functions blocked by that cause and nothing else.

**M6b and M6 are outside both tracks, and they are the stable's work.** Neither is path
work: M6b builds the run-share harness, which measures rather than translates, and M6 is
register allocation, which changes the quality of what the translator already emits
rather than what it can accept. They are ordered against each other and against nothing
else on these two tracks: M6b first, then M6, because an instrument is worth most before
the last things it has to measure, and the number M6b produces is the stable's gate.
Both sit inside the stable rather than the beta.

**M3's place in the beta is the depth criterion.** The call contract has to reach a
depth the corpus needs; that depth is fixed by the depth measurement, and the beta waits
for the measurement rather than shipping a contract whose depth was guessed. The
roadmap's M3 row is amended to state the criterion the measurement fixes, before the
beta is tagged. This is the same decision the release boundary records, stated here
because it is what puts M3 on the load path rather than in a track of its own.

## 3. The ISA-versus-ABI field, as a proposal

**This section proposes a field the census does not carry today.** The cause table in
[`COVERAGE.md`](COVERAGE.md) has three columns - the cause, the sole count and the
affected count - and no field separating the two kinds of work. What follows is what
that field should say, and it becomes a description of the table only when the table
carries it; until then it is this page's reading of the causes, not a property of the
census.

The two kinds of work have different costs and different proofs:

- **ISA** - a decoder or lowering gap. The instruction is expressible on both sides, and
  the work is to emit it: `SBFM` and its aliases, conditional select, the load and store
  families. Its proof is a differential fixture.
- **ABI** - the meaning is the operating system's contract, and no lowering bridges it:
  the syscall number, the argument registers, the result register, the numbering table,
  the structure layouts, and thread-local storage's models. Its proof is a comparison
  against `qemu-aarch64` on the same inputs.

The distinction earns its place because one cause shows the line: the syscall
instruction is ISA and is lowered like any other instruction, while its meaning is ABI.
That is why M4's criterion needed a runtime component and no other decoder milestone
did.

**If the field is added to the table, it is added as its own change**, with the census
re-run at a named commit, and this page then cites that commit instead of proposing it.

## 4. Where the decision appears, and what is left

- [`ROADMAP.md`](ROADMAP.md): the row and the capability gate that called Android the
  engine's consumer are the interface and what it must do. That change landed before this
  page. The two tracks above are the order the milestone list already implies; the page
  keeps its list and this page names the two orders.
- [`AUTONOMY.md`](AUTONOMY.md): two places still name the Android milestone as a
  consumer's - the queue's step after speed, and the open question about what that
  milestone is missing. Renaming them to the interface is a change of its own, and
  section 1 is the standard it is measured against. The question itself does not change
  with the name: whether the milestone is missing isolation or capability is still open,
  and still his.
- [`research/paper.tex`](research/paper.tex): nothing to change. It makes no claim about a
  consumer, and the discussion's payoff is the engine and the measured blocker census.
- The release boundary cites this page for the vendor-ROM exclusion. That page is not in
  the repository yet, so it is named here without a link, and it lands after this one.

## 5. Two interfaces a consumer needs, and the causes they coincide with

Both are engine work that belongs in v1.1 on its own merits, and both are also the
interface a consumer needs. They are written here as the interface's requirements, each
naming the census cause it coincides with rather than quoting a figure: the figures live
in [`COVERAGE.md`](COVERAGE.md) at the commit that carries them.

**R-1, dispatch: a guest-address-to-block map.** A consumer that owns an address space
needs to translate a block at an arbitrary guest PC and enter it from inside translated
code. Shape: a trait the consumer implements, resolved at run time and passed when a unit
is translated; the engine emits the call on `BR` and `BLR` and on a branch whose target is
outside the unit, then jumps to the entry the consumer returns. The consumer owns the map
and the policy; the engine owns the call sequence and the state around it. Acceptance: a
unit containing an indirect branch translates and runs; the resolver is called once per
dynamic branch; a refused target returns to the consumer with the guest PC and the
offending word, with all 31 registers, `SP` and `NZCV` unchanged on that path. It
coincides with the census's indirect branch or call cause and with the call cause the
one-function contract produces.

**R-2, a syscall exit.** A consumer must be able to emulate a syscall and resume. Shape: a
second exit reason beside the step-budget fault, returning with the guest state canonical,
`X8` and `X0`-`X5` intact, and the resume PC identified. Today `SVC` is refused like any
unsupported word, so no guest that makes a syscall can run at all. Acceptance: a function
containing `SVC` translates and runs; the exit fires once per execution; registers are
canonical at the exit; resuming at the returned PC continues correctly; step-budget
accounting is unchanged. It coincides with the census's system call cause, which is the
row M4 is ordered by.

**Why they are here rather than waiting for a consumer.** An interface designed with no
consumer in the room is how the block entry convention ended up in a doc comment instead
of a contract page. Writing the requirements down now is what stops the next interface
being designed the same way, whether or not a consumer is built this quarter.

## 6. The order these documents were written in

The owner set an order, and it is recorded here because nothing else records it.

**Research, then its review, then the restructuring, then the releases and their plans.**
The research produces findings. The review turns findings into decisions. This page is
what the decisions do to the plan. The releases and their plans follow, because a release
boundary drawn before the decisions is a boundary around work that may not exist.

No figure and no date attaches to this section. It records the sequence, not a schedule,
and it is the sequence the repository's own history follows: the census, the review of it,
this page, and then the release boundary.
