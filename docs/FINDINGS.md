# Findings

What this engine learned by being wrong. A register, not a plan.

The code is copyable and the techniques are twenty-five years of published papers, so
the thing that does not get copied is the map of what was tried and what it cost.
**A finding that says "we tried this and it did not help" is worth more than one that
says "we shipped this"**, because the second is visible in the code and the first is
visible nowhere unless a page like this one holds it.

Three rules, all of them already the repository's:

1. **Every finding carries its number and the source of that number** - a commit, a
   `CLAIMS.md` row, or both. A number without a source is not a finding.
2. **A negative finding is not softened.** The voice already exists here:
   [`SPEED_GAP.md`](SPEED_GAP.md) says the epilogue work "cut the stream by 53.2% with
   no measurable speed change", and [`RELEASE_BOUNDARY.md`](RELEASE_BOUNDARY.md) says "a
   negative result that is measured closes M6 as surely as a positive one". That is the
   voice this page uses.
3. **This page indexes the other documents rather than duplicating them.** Where a
   finding's whole content already lives in `SPEED_GAP.md`, `DBT_LITERATURE.md`,
   `RELATED_WORK_EVIDENCE.md`, `CLAIMS.md` or a code comment, the entry is a pointer
   plus what that document does not say. Two documents that explain one mechanism
   disagree within a month.

Each entry states what was tried, the measurement with its population, the conclusion,
the commit, and whether it **closed** a question or **opened** one.

**The consumer's side is elsewhere.** `Maabar` keeps `docs/ENGINE-FINDINGS.md`, the
register of what building against this engine turned up, each finding opening with the
real refusal text and attributed to a Barzek commit. That is a different
document and it stays there - it records a consumer's symptoms, this page records the
engine's own causes. A finding a reader cannot follow from one to the other is half a
finding, so each page names the other.

## 1. A 53.2% cut in the instruction stream moved nothing measurable

**Tried.** Remove the duplicated exit-path writeback: the epilogue wrote the guest
register file back and then a second path wrote it again.

**Measured.** The five-instruction fixture, before and after: the emitted stream shrank
**53.2%**, and the time did not move measurably. Population: one fixture, one host. That
is the whole of the measurement and it is why the result is a bound and not a rate.

**Conclusion.** Removing the duplication is right and it bought no speed. More
importantly, **the fixture cannot rank an optimisation**: a change that removes half the
instructions can be invisible in time, so a fixture-only result cannot decide what to
build next. This is the reason `docs/RELEASE_BOUNDARY.md`'s M6 row requires a workload
that is not the fixture, and it is the reason a win inside the 1.0x to 1.6x band's noise
replaces the milestone with the finding rather than counting as progress.

**Commit.** #174, head `f39cca9`, 27 December 2026.

**Question.** **Closed** - "is the exit-path duplication worth removing for speed" is
answered no, and the answer is what forced the measurement rule.

**Where it lives.** [`SPEED_GAP.md`](SPEED_GAP.md) for the number,
[`RELEASE_BOUNDARY.md`](RELEASE_BOUNDARY.md) row 1 for the criterion it changed.

## 2. `UDF` traps instead of refusing the body, and libc moved by nothing

**Tried.** `UDF #0` was refused at translation time, which refused the whole body it sat
in. It now decodes and traps when execution reaches it, which is what the architecture
says an undefined instruction does.

**Measured.** `libc.so.6`, 2,683 functions, the loader's own map, before and after:
lowered and refused were **identical**. Population: the pinned libc in
`scripts/corpus.lock`, one commit either side of the change.

**Conclusion.** The change is right on principle and buys nothing in coverage - which is
the useful part. **A refusal and a trap are different answers**, and the trap is the
correct one: a body that contains an undefined word can still be translated, entered and
returned from on the paths that never reach the word, and refusing it at translation time
threw that away. The finding is that the architecture's answer and the coverage number
are not the same axis, and a change can be correct and score zero.

**Commit.** `a8c17ac`, merged as #347 (`f8eda6d`), 31 December 2026.

**Question.** **Closed** - `UDF` was not a coverage item, and the ~1 word it accounted
for is not where the decoder's debt is.

**Where it lives.** [`BETA-READINESS.md`](BETA-READINESS.md), which states the
before-and-after identity beside the axis it belongs to.

## 3. A backward branch to a body the map held was refused, because the offset was checked before the address

**Tried.** Two functions in `libc.so.6` lowered under the unit offering and did not lower
under the code map, and neither had a word that explained the refusal:
`cnd_init` reported `invalid ARM64 branch target 0xffffffffffff5460` and `wcscspn`
reported `0xfffffffffffff1a0`.

**Measured.** The number in the message was not an address: it was the callee's address
minus the calling body's base. `cnd_init` at `0x8fa00` branches at `0x8fa10` to
`pthread_cond_init` at `0x84e60`, which is `-0xaba0`; `wcscspn` at `0xa73a0` reaches
`wcschr` at `0xa6540`, which is `-0xe60`. Both targets are inside the image and inside
the unit.

**Conclusion.** **This was a defect in the engine, not a disagreement between two
tools** - and the direction of the mistake matters: the word scan was right and the
verdict was wrong. A branch target computed from a body base is body-relative, so a
backward branch is a negative offset naming a lower address, not an invalid target; the
question is whether the address it names has a body, and that has to be asked of the
address. Asking the offset first refused a branch to a body the map held.

**Commit.** `cc1aec0`, 30 December 2026, "Say what a refused branch target actually is:
an address with no body".

**Question.** **Closed** - and it closed the class, not the instance: the same shape was
then fixed for a branch target that lands on a call-site cut (`ed05721`, 31 December).

**Where it lives.** [`COVERAGE.md`](COVERAGE.md)'s "Where the two views disagree"
records the discovery with the addresses; the rule is a comment in
`crates/translation-core/src/translator.rs` at the check itself, so the next reader meets
it where it applies.

## 4. A body must not carry the padding after its last instruction, and it must not be trimmed at the terminator either

**Tried.** Two ways to give an `.eh_frame` FDE range the extent of the function it names.

**Measured.** An FDE range ends at the next function's alignment boundary, not at this
function's last instruction. On a musl image, where a symbol with `st_size == 0` produces
no body at all, that padding is the only extent there is: `__set_thread_area` is twelve
bytes inside a sixteen-byte range, so the body ended in two `0x00000000` words that are
not instructions and the whole function was refused. The obvious fix - truncate at the
first terminator - would have deleted a real `mov w0, #0; ret` fragment at `0x9bd78` in
`envz_merge`, which follows the `ret` at `0x9bd74`.

**Conclusion.** **Trim trailing zero words and nothing else.** Neither rule is a guess:
the first is what refused a real function, the second is what would have silently
deleted real code from another. A rule that looks obviously right in one direction was
wrong in the other, which is why both are written into the code beside the trim.

**Commit.** `8595720`, 31 December 2026, "A body does not carry the padding after its
last instruction".

**Question.** **Closed** - why a stripped musl body was refused, and why the naive fix
was not the fix.

**Where it lives.** The comment on the trim in
`crates/translation-core/src/guest/code_map.rs`.

## 5. The compiled-in commit kept naming the previous commit

**Tried.** A build stamp: the engine carries the commit that produced it, so a run can
say what it measured instead of what it meant to measure.

**Measured.** With the build script's rerun trigger narrowed to `build.rs` itself, the
stamp survived a checkout and **kept naming the previous commit**. Population: every run
built after a checkout, which is every CI run - so the failure is not rare, it is
systematic and invisible, because the number is right for the wrong tree.

**Conclusion.** A stamp that can lie is worse than no stamp: it turns a run into
evidence for a commit it did not measure. The trigger now reruns on every build, and a
test asserts that `ENGINE_COMMIT` names the checkout - and that test fails rather than
skips when git is present.

**Commit.** `39f60cd`, merged as #367, 31 December 2026.

**Question.** **Closed** - a run can say what produced it, and the test is the proof
rather than the intention.

**Where it lives.** The module comment in
`crates/translation-core/tests/engine_stamp.rs`, beside the test that catches it.

## 6. The gate was green behind three separate stale artifacts

**Tried.** Trust `cargo`'s freshness decision between a local run and CI.

**Measured.** Three separate stale-artifact failures reported green: a test binary built
before an edit, a fingerprint that looked fresh because the edit and the build landed in
the same second, and a release `rlib` from an older enum while the debug one was
current. Population: the local gate, repeatedly, on this tree.

**Conclusion.** Two rules came out of it and both are now in the tree rather than in
anyone's memory. **A same-second tie counts as stale**, because a tie cannot prove which
came first, and `Cargo.toml`, `Cargo.lock` and `build.rs` count as sources, so an edit to
a manifest invalidates an artifact the way an edit to a `.rs` file does
(`scripts/check-artifact-freshness.py`). And **the local gate and the CI gate are one
script** - `scripts/check.sh` - because two lists drifted, and a pull request went up
with a stale cache version after a green local run.

**Commit.** `47732d1` ("ci: one gate, and it is `scripts/check.sh`"), `d53b3c3` ("gate:
refuse a stale artifact instead of measuring with one") and `5fcd466` ("gate: clean both
profiles by default, and say what `--fast` gives up"), all 31 December 2026.

**Question.** **Closed** for the mechanism. **Open** in one respect worth stating: the
individual incidents are not recorded anywhere in the tree, only the rules they produced,
so a reader cannot check the claim that there were three.

**Where it lives.** The header of `scripts/check.sh` and the docstring of
`scripts/check-artifact-freshness.py`.

## 7. The cache-version reachability scan has to exclude test-only imports

**Tried.** Check the cache-version classification against the code rather than trusting
it: a file classified as not-lowering must not be reachable from any lowering file, or
the classification is a claim about intent that fails silently.

**Measured.** Not a count - a false positive. A lowering file that pulls in a helper
under `#[cfg(test)]` would otherwise be reported as reaching it, and the next person
adding a test helper would get a gate failure for it.

**Conclusion.** Test wiring is not emission. `#[cfg(test)]` items are stripped before the
scan, and the reason is written at the function that strips them, because the exclusion
looks like a hole until you know what it is for.

**Commit.** `scripts/check-cache-version.py`'s reachability section.

**Question.** **Closed** - the check can still fail for a real edge, which is the point;
it cannot fail for a test import, which is the correction.

**Where it lives.** The comment block above `strip_test_modules` in
`scripts/check-cache-version.py`.

## 8. A pair of coverage totals cannot show a function that lost its lowering

**Tried.** Measure a change as two totals - the unit offering as the control, the code
map as the change - and compare them.

**Measured.** A function can be accepted by the verdict while the word scan still finds a
blocker inside it. That function is in **neither** column, so neither the pair nor a set
difference over the blocked record can say whether a function lost its lowering: the
total can stay level while one function gains and another loses.

**Conclusion.** **The instrument sorts every function into three buckets, not two** -
lowered, a blocked record, and a disagreement - and the third is recorded rather than
netted out. This is the finding that made the coverage numbers comparable across changes
at all; a pair of totals with a partly unattributed record does not say why either number
is what it is.

**Commit.** Recorded in `docs/CALLS.md` step 2 and in `docs/COVERAGE.md`'s disagreement
section.

**Question.** **Opened** the question of why the two views disagreed - and finding 3 is
the answer for the two functions that started it.

**Where it lives.** [`CALLS.md`](CALLS.md) step 2 and
[`COVERAGE.md`](COVERAGE.md).

## Two findings about the checks themselves

Both are recorded in full in [`CONTRIBUTING.md`](../CONTRIBUTING.md) under "Two ways a
check can be a wall", and both are pointer entries here rather than paragraphs:

- **A required check cannot fire on a stacked pull request.** A workflow that triggers on
  `pull_request` with `branches: [main]` never runs for a pull request opened against a
  feature branch, and when the base branch is deleted and GitHub retargets the pull
  request to `main`, **no event is created - a retarget is not a trigger.** The jobs sit
  at whatever their last state was, and a skipped check does not block a merge. That is
  how a pull request reported "7/7" with the build, clippy, both test runs, the benchmark
  build, the coverage script and the docs-index check never having executed.
- **`--force-with-lease` rejects with `stale info` when the push names a URL rather than
  a remote**, because there is no remote-tracking ref to compare against. The lease has
  to name the expected SHA explicitly.

**Conclusion.** A rule that is not enforced by a script in CI is not a rule, and a check
that does not run is not a check. Both statements are cheap to write and both were paid
for here.

## Named in the gap list, not written here

The register is a harvest and it is not finished. Two items the gap list names have no
source in this tree, so writing them would be writing a claim nobody can check:

- **The input-set flip.** A differential sample that moved from 51 of 53 faults being
  qemu's too, to 53 of 53, after the harness's arguments changed - with the reading that
  the harness was manufacturing most of what it counted. The numbers are not in any
  document here.
- **The `Cargo.toml` stat-cache miss as an incident.** The rule it produced is in
  `scripts/check-artifact-freshness.py`; the incident is not recorded.

Both belong here when someone can point at the run. That is the rule this page is built
on, applied to the page itself.
