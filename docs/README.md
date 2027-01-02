# Documentation Index

This directory contains the project documentation for `Barzek`. The pages that
carry rules or numbers come first, because those are the ones a reader is held to.
Every file in the directory is listed below except this index itself, the two paper
sources under `research/` included. This sentence is a claim about a set, so it is a command:
`python3 scripts/check-docs-index.py` fails when a file here is not listed, and it runs with
the other validation steps on every pull request.

## The pages that own something

- [Roadmap](./ROADMAP.md): the plan, the release map, and the v1.1 milestones with their pass criteria. It also records where the plan was wrong.
- [Scoreboard](./SCOREBOARD.md): owns the current value of every number the project quotes, with the commit and the tool that produced it.
- [Corpus dependencies](./CORPUS-DEPENDENCIES.md): the two sibling packages the corpus set needs but does not measure, pinned by size and SHA-256, and the check that fails on any `DT_NEEDED` edge the library directory cannot answer.
- [Coverage](./COVERAGE.md): the current coverage figure with its population, input set and commit, then the record of every run this page has carried newest first, the pinned corpus, the greedy order, and the limits of both.
- [Claims](./CLAIMS.md): the register of every claim the project rests on, marked quoted, derived or inference, with its source.
- [Autonomy](./AUTONOMY.md): what runs while the owner is away, what is decided without him, what waits, and when the loop stops.
- [Owner](./OWNER.md): the decisions only the owner can make, what each costs, and what happens if none is made.
- [Decisions](./DECISIONS.md): the ledger of what was decided in the conversation with the owner, each row with the date it was taken and the place here that carries it, and the corrections that are settled.
- [Conflicts](./CONFLICTS.md): the audit of that conversation against this repository: what the documents contradict, what was decided and never written, and what work stopped being mentioned.
- [Restructuring](./RESTRUCTURING.md): the scope decision that a vendor ROM, a vendor UI and running a vendor OS on a PC are out of the project, and the two tracks the milestones are ordered on.
- [Release boundary](./RELEASE_BOUNDARY.md): what the beta contains, what the stable adds on top of it, and what is out of both, each row with its gate or the reason it has none.
- [Glossary](./GLOSSARY.md): the field's words and this engine's own, each marked with the project it belongs to, with the counts that chose the entries and the commit they were measured at.

## The repair plan's working notes

- [Repair plan](./REPAIR-PLAN.md): the seven steps in the order they were taken, the test each one names, the merge that closed it, what step 7 proved and against what, and the two items that are not closed.
- [Step 4 notes](./STEP-4-NOTES.md): the sites that baked an address into a translation, the ABI touchpoints the fix moves, the measured red of the two tests that cover the single-body path and the unit path, and the answer to what the cache keys on.
- [Step 7 notes](./STEP-7-NOTES.md): zlib's own `adler32_z` run against zlib's answers, the fixture's provenance and licence, and the qemu CI leg that was attempted, failed, could not be read, and was taken back out rather than shipped red.

## The milestone the repair makes possible

- [The corpus runs](./MILESTONE-CORPUS-RUNS.md): the milestone after the repair - libc loads, glibc's own `jrand48_r` runs through the engine, and the answer is compared with `qemu-aarch64` - with the funnel that chose the specimen, the measured count of bodies at addresses no symbol names, the six steps and the test each one names, and what is deliberately out of it.
- [Advanced SIMD](./MILESTONE-ADVANCED-SIMD.md): the next milestone - the four string bodies glibc's vector code hides in, `strchr`, `strnlen` and `strncpy`'s two unnamed callees - each with the word it refuses on, the six steps and the test that decides each, the lane-by-lane lowering and the speed claim it does not make, and what is deliberately not in it.
- [Slice: the run-share harness](./SLICE-M6B-CORPUS-SHARE.md): the acceptance criteria for completing M6b - the control library, the oracle half and the corpus share - written before the code, with what it deliberately leaves out and the refusal-cost decision recorded.
- [The next milestone](./MILESTONE-NEXT.md): what the corpus says the engine is short of - the class table and the four versions of it that were the instrument rather than the engine, the 1.2% disagreement rate and the 17.4% share that is not a coverage claim, the 0.08 percentage point floor as the resolution of the instrument, four separable slices each with its acceptance sentence, and the beta scope question as one question with both branches and a recommendation.

## The problem statements and the methods

- [Relocations](./RELOCATIONS.md): the v1.1 M1 problem statement, the relocation types the loader applies, the ones it refuses, and how each is proved.
- [Symbol binding](./SYMBOLS.md): the v1.1 M2 problem statement, what resolving an import means, and what each refusal says.
- [Inter-function calls](./CALLS.md): the v1.1 M3 problem statement and the three kinds of call target.
- [Bitfield](./BITFIELD.md): the v1.1 M3b specification, its pass number, and the arithmetic behind it.
- [Thread-local storage](./TLS.md): the v1.1 M5 problem statement, the two models the corpus uses, and what the milestone leaves out.
- [Lazy body discovery](./LAZY-DISCOVERY.md): the design for a map that grows at run time - the measurement that rules the linear sweep out for musl, the four things a discovered body ends at, provenance, the overlap rule in both orders, and where invalidation goes.
- [Criteria](./CRITERIA.md): the two pass criteria that could not be checked as written, and what replaced them.
- [Beta readiness](./BETA-READINESS.md): the nine things a `v1.1.0-beta` contains, each read against the tree at one commit - met, met with a caveat, or not met, with what would meet it and how far off it is.
- [Testing](./TESTING.md): how to run the validation gates, the tests and the benchmarks.
- [Oracle](./ORACLE.md): the differential harness and its qemu adjudication.
- [Findings](./FINDINGS.md): what the engine learned by being wrong - each entry with what was tried, the measurement with its population, the commit, and whether it closed a question or opened one, with the consumer's side kept in Maabar's own register.
- [Benchmarks](./BENCHMARKS.md): the speed measurement, its host, and what it does not measure.
- [Translation model](./TRANSLATION_MODEL.md): what a translated block is, and what the engine guarantees about one.
- [NativeBridge ABI contract](./NATIVE_BRIDGE_CONTRACT.md): the exported `NativeBridgeItf` surface, the supported entry points, and the safety and compatibility expectations.
- [Related-work evidence](./RELATED_WORK_EVIDENCE.md): the arm64-to-x86_64 study gathered on 26 December 2026, with a source for every claim and its inferences labelled, read as evidence of what other engines do rather than of what this one does.
- [Android verification](./ANDROID_VERIFICATION.md): what can and cannot be verified against real AArch64 Android from this project's position, gathered on 27 December 2026, with every claim marked VERIFIED, INFERRED or UNTESTED and an explicit list of what is not verified.
- [DBT literature](./DBT_LITERATURE.md): the classic dynamic-binary-translation papers read against this engine, with the sources it came from, what each one measured, and the ones it could not get named rather than guessed at.
- [Speed gap](./SPEED_GAP.md): where the difference between a 13.29x translator and a 1.4x one comes from, technique by technique, with what each engine publishes and what this one does not yet have, and every inference labelled as one.

- [Ifunc slots](./IFUNC-SLOTS.md): what the loader records for `R_AARCH64_IRELATIVE`, the capability word the engine declares and why it is one constant, the ordering requirement `_rtld_global_ro` creates, and what the pinned libc's two slots resolve to.

## The research record

- [Research sources](./research/): `paper.tex`, the structure of the project's design record, and `claims.tex`, the number macros generated from [Claims](./CLAIMS.md). `make -f Makefile.paper paper` regenerates the macros and builds it, and no digit in it is typed by hand.

It is an internal design record and not a submission: it is not submitted anywhere and
no venue is planned (`docs/DECISIONS.md` row 49). Cutting a release in this repository
is a different thing and is not publishing outside the project. The numbers section, the claims register, the
typed-figure gate and the acmart build all stay, because they are the record of what
the project measured.

## Scope

The workspace is a Rust proof-of-concept for translation/cache primitives and a NativeBridge-facing C ABI surface. For contribution rules and boundaries, see [`../CONTRIBUTING.md`](../CONTRIBUTING.md).
