# Running the project while the owner is away

**Written 26 December 2026, before he left.** `main` is at `49394c9`. Every state
below was read from the repository or a tool on that date, and each one names
where it was read from.

## Goal

One question, answered so that a reader can check it afterwards: **what happens
between the owner leaving and the next thing that needs him, and how would
somebody confirm it happened that way rather than trusting this page?**

The answer this page gives: the queue below runs in that order, each item with a
criterion that was fixed before its work started; four kinds of decision are taken
without him and seven wait for him; five conditions stop a line of work and are
recorded rather than absorbed; and he gets one short report in the scoreboard
issue when he is back. The loop only turns while something wakes it, so the last
section says what the cadence is, in terms a person could keep by hand.

## What exists today, and what that means for the queue

| fact | state | read from |
| --- | --- | --- |
| `main` | `49394c9`, "Merge pull request #96", 26 December 2026 | `git fetch origin`, `git rev-parse` |
| M3, inter-function calls | **implemented**: PR #91 merged (`d8fb7d8`), `docs/CALLS.md` on `main`, the return rules in rules 5 and 6 | `git log --oneline origin/main` |
| M3's measurement | **not taken**: `docs/COVERAGE.md` records its result at `5474966`, which is 39 commits behind `main` | `docs/COVERAGE.md`, `git rev-list --count 5474966..origin/main` |
| M3b, the bitfield family | **specified** in PR #94, not started | `docs/BITFIELD.md` on `docs/bitfield-m3b` |
| Three docs PRs | #93 `docs/OWNER.md`, #94 `docs/BITFIELD.md`, #95 `docs/ROADMAP.md`, each waiting on a verdict | `tools github list-pull-requests` |
| Branch protection on `main` | pull request required, three required checks, administrators included, **zero required approvals** | rule 88366435, recorded in `docs/OWNER.md` |
| Codespaces | exhausted until the period rolls on 1 January; a Rust toolchain installs per sandbox instead | recorded in `docs/OWNER.md`, verified 26 December 2026 |

Two consequences worth stating rather than discovering:

- **A merge is a decision, not a check.** Branch protection requires a pull
  request; it does not require an approval count. So the rule that a merge needs a
  signed verdict naming the head is a discipline the agents keep, and the only
  thing that enforces it is this page and the reviewer.
- **Every number in the repository is 39 commits stale at the moment he leaves.**
  The coverage result, and everything downstream of it, describes code that is not
  the code on `main`.

## 1. The queue

In order. "Next action" is one line a person could start on; "done" is what a
reader checks, not what the worker claims.

| # | item | next action | done when |
| --- | --- | --- | --- |
| 0 | Land the three docs PRs | the reviewer reads each head and signs a verdict naming it; then merge in the order #95, #94, #93 | `main` carries `docs/BITFIELD.md`, `docs/ROADMAP.md` and `docs/OWNER.md`, and the three branches are deleted |
| 1 | Measure M3 | run the corpus harness at `main` (`python3 scripts/blocker-report.py`), then publish the row with its commit | `docs/COVERAGE.md` carries a result measured at a commit that contains `d8fb7d8`, and the share is at least 4,663 of 9,325 functions, 50.0% |
| 2 | M3b, the bitfield family | work the steps in `docs/BITFIELD.md` | the report shows at least 389 newly translated functions, function by function, and no function that translated at the branch point stopped translating |
| 3 | M4, a syscall surface | write the specification the way M3b was written, then implement it | a guest calling each supported number returns what the host call returns through the same trap path, and an unsupported number returns a named error |
| 4 | M5, TLS in the models the corpus uses | implement initial-exec, then `TLSDESC` | `libstdc++` loads with no refused fixup of a type the sequence covers, a function reading and writing a thread-local through a `TLSDESC` descriptor returns what `qemu-aarch64` returns, and an initial-exec value survives a call boundary |
| 5 | M5b, ifunc resolvers | implement `R_AARCH64_IRELATIVE` per its section in `docs/ROADMAP.md` | `libc.so.6` loads with no refused fixup of a covered type, and a call through each of the `memchr` and `strlen` slots returns what `qemu-aarch64` returns, with the ordering fixture green |
| 6 | M6b, the run-share harness | build the control library and the two halves of the harness | the harness reports the control library running, attempts every function the coverage harness counts, and publishes a share per library and for the corpus with its commit |
| 7 | M6, register allocation | measure first, then change the allocator if the measurement says allocation is where the gap is | the `backend_comparison` translator row improves on the same host and the same fixture, with the differential suite unchanged and coverage not lower |
| 8 | M7, the library runs unmodified | re-prove the beta's demonstration on the stable's code and publish the corpus-wide share | the named library and the named function that calls another return what `qemu-aarch64` returns, and the share is published with its commit |

**Why this order and not another.** Item 0 first, because the three documents are
the instructions the rest of the queue follows, and a milestone implemented
against a document that is still a proposal is a milestone with two sources of
truth. Within item 0 the merge order is mechanical rather than editorial: #94
cross-references sections that #95 creates, so #95 lands first and #94's links
resolve; #93 is last because nothing in the queue depends on it. Item 1 before item 2, because M3b's pass number is a delta measured against
a base, and the base is 39 commits old. Everything after that is the roadmap's own
order, which is fixed there and is not re-litigated here.

**The queue does not end at item 8.** The ten milestones are the floor of the
release, not the whole of it, and `docs/ROADMAP.md` carries the order for what
comes after them: a real program runs, then speed, then the Android consumer, then
whatever earns its place by a measured number. Each new item enters this table the
same way, with a criterion fixed before its branch opens.

## 2. What is decided without him, and what waits

Cases, not categories, so that a reader can point at one and say whether the rule
covered it.

**Decided by the agents, and recorded at once:**

| case | who decides | what is recorded, and where |
| --- | --- | --- |
| `main` is red | revert first, investigate after; the director decides | the revert's sha and a note in #87 naming what was reverted and why |
| A published criterion is found wrong | the director | a decision naming the old number, the new one and the reason, in the document that carries it and in #87; never an edit in place |
| Two implementations both meet a criterion | the director | the choice and its reason in the PR body, so the next reader knows why the other one lost |
| A superseded PR is closed | the director | a closing comment that names what supersedes it |
| A new milestone is added to the queue | the director | a row, a subsection and a criterion, with the date; frozen when its branch opens |
| A branch is deleted | the director, and only if its work is merged | the merge commit that contains it |

**Waits for him, and is written down so he can do it in one batch:**

| case | why it waits |
| --- | --- |
| A release, a tag, or publishing artifacts | the charter reserves releases to him, and a tag cannot be untagged without lying to everyone who fetched it |
| A change of mission or scope, including renaming and the licence | reserved to him |
| Anything that costs money | reserved to him |
| Deleting a branch with unmerged work, or any data | reserved to him; the work is not recoverable from the merge history |
| Anything needing his second factor: approvals on `main`, private vulnerability reporting, account or security settings | his credentials; `docs/OWNER.md` carries the list and what each one takes |
| A defect that changes what a milestone means | it is a scope decision wearing a bug's clothes |
| A question the repository cannot answer | it needs his judgement, and guessing produces a plausible wrong answer |

## 3. When the loop stops

Five conditions stop a line of work. None of them stops the project, and none of
them is allowed to stop silently: each is recorded before the next item starts.

| condition | what happens instead of stopping |
| --- | --- |
| `main` is red and the revert does not fix it | the failing check, its output and the revert are recorded in #87; the queue continues on items that do not need `main` green |
| A criterion turns out to be unmeetable | the arithmetic that shows it is recorded in #87 with the criterion quoted; the item is parked, not quietly rewritten |
| Two documents contradict each other and neither is obviously wrong | both are named, with the line in each, in #87; the item that depends on the contradiction is parked |
| The work needs a decision the charter reserves | it goes on the batch list for his return, with the one-line question and the options |
| A measured number contradicts a published one in a way that changes a plan | the correction is recorded as in section 2, and the plan that rested on the old number is named |

**Where the record lives: the scoreboard issue, #87.** One comment per stop, in a
fixed shape: date, what was being attempted, what happened, what is needed, and
what continues meanwhile. A stop recorded anywhere else - a PR comment, a branch
name, a memory file - is a stop that will be lost, because #87 is the one page
that is read first.

## 4. What he gets when he returns

One comment in #87, titled "While you were away", with five lines and no more:

1. **What landed.** Each PR with its number and the sha it merged at.
2. **What the numbers did.** Coverage and run share, before and after, each with
   the commit it was measured at. A number that was not re-measured says so.
3. **What stopped, and why.** One line per stop, pointing at the comment that
   records it.
4. **What needs him.** The batch, in the order of `docs/OWNER.md`, each with the
   time it takes and what it unblocks.
5. **What is running now.** The queue item in flight, and what would show it is
   done.

The shape is fixed so that he can read it in one sitting, and so that a reader can
tell a quiet week from a stalled one: a report with nothing in line 1 and nothing
in line 3 is a week where the loop did not turn.

## 5. What will not happen, even if it looks efficient

- **Weakening a criterion to make a milestone pass.** The criteria are the only
  thing standing between a large release and a vague one.
- **Merging without a signed verdict naming the head.** The verdict is the only
  evidence that a second reader looked at that exact diff.
- **Reporting a number nobody measured.** Every number carries the commit it was
  measured at, or says it is a prediction.
- **Lowering the high-water mark.** A bar that can be lowered is not a bar, and the
  mark exists to make lowering it impossible without a record.
- **Deleting a branch with unmerged work.** Nothing recovers it afterwards.
- **Publishing a release or a tag.** It is his, and it is the one action that
  cannot be taken back quietly.
- **Editing a published number in place.** The correction is a decision with a
  date, or the history is worth nothing.

## 6. The clock, and what each check looks at

The loop only advances when something wakes it. If nobody messages and nothing
fires, the project sits still and everything above is fiction. So the cadence is
part of the plan, and it is written in terms a person could keep with no agents at
all.

**Three layers, not one cadence.**

1. **The agents' own reports drive the loop.** When a writer finishes a step, a
   reviewer signs a verdict, or a check goes red, the report wakes the director
   within seconds. While work is genuinely in flight the loop turns on its own, and
   this layer needs no clock at all.
2. **A recurring check every four hours is the net**, for when nothing is firing: a
   stalled branch, a verdict that never came, a number that moved without a report.
   It reads the four things below and does nothing else.
3. **A tighter check only when something is stalled** - a check that has not run, a
   verdict outstanding past its work - which is the director's judgement, and is
   recorded when it is taken so the next reader knows why the net tightened.

A 30-minute poll would be a substitute for a report rather than a complement to
it, and would burn the very thing the reports exist for. The four-hour check is
deliberately slow: its job is to notice silence, not to do the work.

**What each wake checks, in this order:**

1. **CI on the branch in flight.** The three required checks by name. A red check
   is a stop condition only if the revert does not fix it.
2. **The open PRs and their heads.** `git fetch origin`, then `git rev-parse
   origin/<branch>` for each. The pull-request list endpoint has served a stale head
   and a stale body on this repository, so it is not the source of truth.
3. **The queue item's own next action.** Section 1, the row for the item in flight,
   read as an instruction rather than as a description.
4. **The numbers against their sources.** The scoreboard's four figures, each
   checked against the commit or command it names. A figure that cannot be
   re-derived is a figure to report, not one to repeat.

**A wake that finds nothing changed does not report.** The record is the scoreboard,
not a stream of "no change". A wake that finds a stop condition records it and then
picks up the next item that does not depend on it.

**If a person takes over,** they run the same four checks in the same order, and
the same rules in sections 2, 3 and 5 apply. Nothing in this page depends on the
worker being an agent, which is the test of whether it is a plan or a wish.

## Limits of this page

- It does not decide what the release contains; `docs/ROADMAP.md` does, and this
  page only says in what order that work happens.
- It does not set the criteria; each milestone's own document does, and this page
  repeats them only as the thing to check.
- It assumes the reviewer keeps reading heads while he is away. If the reviewer
  stops, item 0 cannot complete and the queue stops behind it: that is a stop
  condition of the first kind, and it is recorded in #87 rather than worked around.
- It does not know whether CI minutes, Codespaces or a Rust toolchain will be
  available on any given day. Each item that needs one says so, so that the failure
  is named when it happens rather than after.
