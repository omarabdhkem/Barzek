# Running the project while the owner is away

**Written 26 December 2026, before he left. Revised the same night, after the
reviewer ran the first item and could not finish it, and again when row 0 ran.** Every state below was read
from the repository or a tool on that date, and each one names where.

## Goal

One question, answered so that a reader can check it afterwards: **what happens
between the owner leaving and the next thing that needs him, and how would
somebody confirm it happened that way rather than trusting this page?**

The answer: the queue below runs in that order, each item with a criterion fixed
before its work started; eight kinds of decision are taken without him and seven
wait for him; six conditions stop a line of work and are recorded rather than
absorbed; he gets one short report in the scoreboard issue when he is back; and
the loop is driven by the agents' own reports, with a four-hour net and a daily
read of the repository. The loop does not end at a release either: shipping is a
row in the scoreboard, not an ending, and section 8 says what happens at the
boundary.

## What exists today, and the thing that is wrong with it

| fact | state | read from |
| --- | --- | --- |
| `main` | `a185c8d`, "Merge pull request #93" | `git fetch origin`, `git rev-parse` |
| The three docs PRs | **merged**: #95 (`d0ac7d4`), #94 (`9ebd949`), #93 (`a185c8d`) | `git log --oneline origin/main` |
| M3, inter-function calls | **part landed, not met**: #91 merged (`d8fb7d8`) and `docs/CALLS.md` is on `main`; by the milestone's own done-when the milestone is not met - the harness cannot yet produce its number, and the branch and indirect remainders are unbuilt | `git log --oneline origin/main`, `docs/CALLS.md` |
| The three call causes, sole cause | 2,193 functions blocked on a `BL` to another function and nothing else, 1,206 on a branch leaving the body and nothing else, 291 on `BR`/`BLR` and nothing else: 3,690 functions, 39.6% of the corpus | `docs/CALLS.md:12-15` |
| M3's floor | 4,663 of 9,325 functions, 50.0%, fixed before the work and deliberately below the 53.4% prediction | `docs/CALLS.md:23` |
| M3's measurement | **unchanged, not merely stale**: `docs/COVERAGE.md` records its result at `5474966`, which is 71 commits behind `main` | `docs/COVERAGE.md`, `git rev-list --count 5474966..origin/main` |
| What that number does | the reviewer ran the harness at the tree containing #91 and got **1,291 of 9,325**, the scoreboard's figure exactly | the reviewer, reported 26 December 2026; not run in my sandbox |
| Why | `word_causes` pushes `CAUSE_CALL_OUTSIDE` for any `BL` whose target lies outside the function's own size, without asking the translator (`crates/proxy-bridge/examples/real_coverage.rs:560`) | the file, read 26 December 2026 |
| Branch protection on `main` | pull request required, three required checks, administrators included, **zero required approvals** | rule 88366435, recorded in `docs/OWNER.md` |
| Codespaces | exhausted until the period rolls on 1 January; a Rust toolchain installs per sandbox | `docs/OWNER.md`, verified 26 December 2026 |

**Amended after row 0 ran.** Two rows above are no longer true. The harness can
now produce its number, because it translates a unit that contains the callee
instead of declaring the call a cause first, and that number is **1,292 of 9,325,
13.9%** at `247ec72`, against **1,291, 13.8%** for the previous tool on the same
tree. The arithmetic in the two paragraphs below — 1,291 plus 2,193 is 3,484 —
was performed over the previous instrument, which could not see the callee, and
it does not hold: a unit has to contain the callee's whole body, so the call only
pays when the callee also lowers. Of the 2,193 functions blocked on a call and
nothing else, one lowers with the callee present, 363 are re-attributed to a
blocker inside the callee, and 1,829 have a call whose target has no body to
include — 71% of the corpus's direct calls go to a PLT stub, which ends in an
indirect branch. The call mechanism's own share of the corpus is one function,
and M3's floor is not reachable by the call work. [`COVERAGE.md`](COVERAGE.md)
carries the numbers, the unit and the two baselines. The queue rows below are
left as written; which row runs next is set separately.

**The coverage number did not go stale, it stayed put, and that is the worse of
the two.** The code moved 71 commits and the number did not move at all, because
the instrument cannot see the work: it decides that a call leaves the function
before it asks whether the engine still refuses calls. A stale number at least
tells you it is old. This one looks current and is blind.

That is why the queue starts with the instrument rather than with the milestone.

**And the queue is ordered by what each row unblocks, because the arithmetic says
the first run cannot reach the floor.** The three call causes, sole cause, are
2,193 functions blocked on a `BL` and nothing else, 1,206 on a branch leaving the
body and nothing else, and 291 on `BR`/`BLR` and nothing else: 3,690 functions,
39.6% of the corpus, on top of the 1,291 that lower today (`docs/CALLS.md:12-15`).
A unit that contains the callee answers the 2,193 and nothing else, so 1,291 plus
2,193 is 3,484, which is 37.4% - short of the floor by 1,179. The branch remainder
supplies 1,206 of those and the indirect remainder the other 291, which is how
4,981, 53.4%, becomes reachable; the floor sits deliberately below it
(`docs/CALLS.md:23`).

**What unit the harness builds is part of the measurement, not a detail of the
tool.** A unit containing the callee answers `BL` and only `BL`. A per-library
unit answers something else, and a number it produces is a property of the
instrument until somebody states which unit produced it. So the row 0 PR states
its unit in the description and in the tool's own output, and the scoreboard
repeats it beside the number.

## 1. The queue

In order. "Next action" is one line a person could start on; "done" is what a
reader checks, not what the worker claims.

| # | item | next action | done when |
| --- | --- | --- | --- |
| 0 | Teach the instrument to see calls | its own PR: make the harness translate a unit that contains the callee, instead of declaring the call a cause before asking the translator | the harness, run at a tree containing `d8fb7d8`, reports a number different from 1,291, and the cause table no longer lists calls the engine accepts |
| 0b | Restate the baseline with the new instrument | re-run the new harness at `5474966` | both baselines are recorded in `docs/COVERAGE.md`: the old tool's number at that commit and the new tool's number at the same commit, each labelled with the tool that produced it |
| 1 | The out-of-function branch remainder, `B` | translate a branch whose target lies outside the body: the code map, on-demand translation, the return rule and refusal outside the image, per `docs/CALLS.md` step 2 | the 1,206 functions blocked on that cause and nothing else lower, and the corpus share is **at least 4,690, 50.3%** - above the milestone floor of 4,663 on this row alone |
| 2 | The indirect-call remainder, `BR`/`BLR` | first add `(library, symbol, offset, cause set)` per blocked function to `blocker-report.json`, so the 291 can be named as a set; then the decode and the call through a resolved GOT slot, per `docs/CALLS.md` steps 1 and 3 | the 291 functions blocked on that cause and nothing else lower, and the corpus share is **at least 4,981, 53.4%** |
| 3 | Measure M3 | run the restated harness at `main` | `docs/COVERAGE.md` carries a result at a commit containing `d8fb7d8`, produced by the restated tool, and the share is at least 4,663 of 9,325 functions, 50.0% |
| 4 | M3b, the bitfield family | work the steps in `docs/BITFIELD.md` | the report shows at least 389 newly translated functions, function by function, and no function that translated at the branch point stopped translating |
| 5 | M4, a syscall surface | write the specification the way M3b was written, then implement it | a guest calling each supported number returns what the host call returns through the same trap path, and an unsupported number returns a named error |
| 6 | M5, TLS in the models the corpus uses | implement initial-exec, then `TLSDESC` | `libstdc++` loads with no refused fixup of a type the sequence covers, a function reading and writing a thread-local through a `TLSDESC` descriptor returns what `qemu-aarch64` returns, and an initial-exec value survives a call boundary |
| 7 | M5b, ifunc resolvers | implement `R_AARCH64_IRELATIVE` per its section in `docs/ROADMAP.md` | `libc.so.6` loads with no refused fixup of a covered type, and a call through each of the `memchr` and `strlen` slots returns what `qemu-aarch64` returns, with the ordering fixture green |
| 8 | M6b, the run-share harness | build the control library and the two halves of the harness | the harness reports the control library running, attempts every function the coverage harness counts, and publishes a share per library and for the corpus with its commit |
| 9 | M6, register allocation | measure first, then change the allocator if the measurement says allocation is where the gap is | the `backend_comparison` translator row improves on the same host and the same fixture, with the differential suite unchanged and coverage not lower |
| 10 | M7, the library runs unmodified | re-prove the beta's demonstration on the stable's code and publish the corpus-wide share | the named library and the named function that calls another return what `qemu-aarch64` returns, and the share is published with its commit |

**Why the instrument comes before the milestone.** M3's criterion is 4,663
functions, and the only tool that can produce a number for it currently cannot see
the thing M3 did. Measuring with it would either report the old figure or invite
somebody to restate the criterion in the number the old tool can produce, and that
is lowering a pass condition to fit an instrument, which section 5 forbids. So the
tool is fixed first, and the baseline is restated at the same commit with both
numbers recorded, so that a change in the tool shows up as a change in the tool
rather than as progress in the engine.

**A change to the measuring tool is its own pull request.** No number is compared
across a tool change until the baseline has been restated with the new tool, and
both baselines - the old tool's and the new tool's, at the same commit - are
recorded in `docs/COVERAGE.md` with the tool that produced each. Without that rule
a tool change and an engine change become one number moving, and nobody can say
which one did it.

**Rows 1 and 2 are floors, not exact transitions.** Row 0's done-when is
deliberately open - any number other than 1,291, on a unit the row's PR states - so
the share after it may be under 3,484 (the unit answered `BL` and not all of the
2,193) or already past 4,690 (a per-library unit answers more than the function
causes). A row is therefore done when the share is at least its floor, and a row
whose floor row 0's unit has already cleared is closed with a note saying so and
naming the tool that produced the number: the work was answered by an instrument
change, and the tool-change rule is what makes that a recorded result rather than a
row silently skipped.

**A row that misses its own floor is not done, and it is worked on.** It is built
and short, which is neither a milestone nor an unbuilt row: the answer is more work
on the same row, never a message to him. Only a milestone whose rows are all done
and still under its floor is a defect that goes on his list.

**A milestone that lands below its floor is not a stop.** It is a defect that
changes what the milestone means, so it goes on his list, and the queue continues
with whatever does not depend on it. The alternative - stopping the project at the
first number under a bar - is how a plan meant to run for a day lasts a week. The
order of the table is what keeps this rule apart from a partial milestone: a run at
37.4% with the branch row unbuilt is a part of M3 landed, not a milestone that
failed, and the arithmetic above is why the two cannot be confused.

**The queue does not end at its last row.** The ten milestones are the floor of the
release, not the whole of it, and `docs/ROADMAP.md` carries the order for what
comes after: a real program runs, then speed, then the Android consumer, then
whatever earns its place by a measured number. Each new item enters this table the
same way, with a criterion fixed before its branch opens. The table does not stop
at a release either; section 8 says what happens at the boundary.

## 2. What is decided without him, and what waits

Cases, not categories, so a reader can point at one and say whether the rule
covered it.

**Decided by the agents, and recorded at once:**

| case | who decides | what is recorded, and where |
| --- | --- | --- |
| `main` is red | revert first, investigate after; the director decides | the revert's sha and a note in #87 naming what was reverted and why |
| A published criterion is found wrong | the director | a decision naming the old number, the new one and the reason, in the document that carries it and in #87; never an edit in place. The M1 applied count corrected by #98 is the first instance, and both halves are owed: the document's number and a #87 comment |
| A measuring tool changes | the director, as its own PR | both baselines at the restatement commit, in `docs/COVERAGE.md`, each labelled with its tool |
| Two implementations both meet a criterion | the director | the choice and its reason in the PR body, so the next reader knows why the other one lost |
| A superseded PR is closed | the director | a closing comment that names what supersedes it |
| A new milestone is added to the queue | the director | a row, a subsection and a criterion, with the date; frozen when its branch opens |
| A release boundary is reached | the director drafts the next release's milestone list by the same rule as this one's, every criterion dated, and puts it in `docs/ROADMAP.md` | the draft, the date it was written, and each criterion with its number and the tool that produces it; the release itself waits for him |
| A branch is deleted | the director, and only if its work is merged | the merge commit that contains it |

**Waits for him, and is written down so he can do it in one batch:**

| case | why it waits |
| --- | --- |
| A release, a tag, or publishing artifacts | the charter reserves releases to him, and a tag cannot be untagged without lying to everyone who fetched it |
| A change of mission or scope, including renaming and the licence | reserved to him |
| Anything that costs money | reserved to him |
| Deleting a branch with unmerged work, or any data | reserved to him; the work is not recoverable from the merge history |
| Anything needing his second factor: approvals on `main`, private vulnerability reporting, account or security settings | his credentials; `docs/OWNER.md` carries the list and what each one takes |
| A defect that changes what a milestone means, including a milestone that lands below its floor | it is a scope decision wearing a bug's clothes |
| A question the repository cannot answer | it needs his judgement, and guessing produces a plausible wrong answer |

## 3. When the loop stops

Six conditions stop a line of work. None of them stops the project, and none is
allowed to stop silently: each is recorded before the next item starts.

| condition | what happens instead of stopping |
| --- | --- |
| `main` is red and the revert does not fix it | the failing check, its output and the revert are recorded in #87; the queue continues on items that do not need `main` green |
| A criterion turns out to be unmeetable | the arithmetic that shows it is recorded in #87 with the criterion quoted; the item is parked, not quietly rewritten |
| **The instrument cannot see the work** | the number is reported as blind rather than as unchanged, the tool fix becomes a queue item, and nothing is measured against that number until it is fixed. This was item 1's state on 26 December: the harness reported 1,291 at a tree containing the call work |
| Two documents contradict each other and neither is obviously wrong | both are named, with the line in each, in #87; the item that depends on the contradiction is parked |
| The work needs a decision the charter reserves | it goes on the batch list for his return, with the one-line question and the options |
| A measured number contradicts a published one in a way that changes a plan | the correction is recorded as in section 2, and the plan that rested on the old number is named |

**Where the record lives: the scoreboard issue, #87.** One comment per stop, in a
fixed shape: date, what was being attempted, what happened, what is needed, what
continues meanwhile. A stop recorded anywhere else - a PR comment, a branch name,
a memory file - is a stop that will be lost, because #87 is the page that is read
first.

## 4. What he gets when he returns

One comment in #87, titled "While you were away", with five lines and no more:

1. **What landed.** Each PR with its number and the sha it merged at.
2. **What the numbers did.** Coverage and run share, before and after, each with
   the commit it was measured at and the tool that measured it. A number that was
   not re-measured says so.
3. **What stopped, and why.** One line per stop, pointing at the comment that
   records it.
4. **What needs him.** The batch, in the order of `docs/OWNER.md`, each with the
   time it takes and what it unblocks.
5. **What is running now.** The queue item in flight, and what would show it is
   done.

The shape is fixed so he can read it in one sitting, and so a reader can tell a
quiet week from a stalled one: a report with nothing in line 1 and nothing in line
3 is a week where the loop did not turn.

## 5. What will not happen, even if it looks efficient

- **Weakening a criterion to make a milestone pass.** The criteria are the only
  thing standing between a large release and a vague one.
- **Merging without an approving verdict naming the head.** The consequence is not
  that it was unwise: the merge is reverted, and the PR re-opens with a verdict at
  its head. A merge without one is undone rather than forgiven.
- **Reporting a number nobody measured.** Every number in the scoreboard carries
  the commit and the tool that produced it. A prediction belongs in the PR body,
  where it can be argued with, not in the scoreboard, where it would be read as a
  result.
- **Lowering the high-water mark.** A bar that can be lowered is not a bar, and the
  mark exists to make lowering it impossible without a record.
- **Deleting a branch with unmerged work.** Nothing recovers it afterwards.
- **Publishing a release or a tag.** It is his, and it is the one action that
  cannot be taken back quietly.
- **Editing a published number in place.** The correction is a decision with a
  date, or the history is worth nothing.
- **Treating a ship as an ending.** A release closes a list of milestones, not the
  loop. The next release starts under the same rules, and no criterion from the
  last one is inherited without being re-read, re-dated and, where its tool has
  changed, restated.

## 6. The clock, and what each check looks at

The loop only advances when something wakes it, so the cadence is part of the
plan, and it is three layers rather than one rate.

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

**What each four-hour check reads, in this order:**

1. **CI on the branch in flight.** The three required checks by name. A red check
   is a stop condition only if the revert does not fix it.
2. **The open PRs and their heads.** `git fetch origin
   refs/heads/<branch>:refs/remotes/origin/<branch>`, then `git rev-parse
   origin/<branch>` for each. The branch ref is fetched explicitly because a clone
   whose refspec maps only `main` - this repository's default - updates nothing on
   a plain `git fetch origin`, and a tracking ref that does not exist or does not
   update fails silently: the reader concludes the push did not land. The
   pull-request list endpoint has served a stale head and a stale body on this
   repository, so it is not the source of truth either.
3. **The queue item's own next action.** Section 1, the row for the item in flight,
   read as an instruction rather than as a description.
4. **The numbers against their sources.** The scoreboard's four figures, each
   checked against the commit, tool and command it names. A figure that cannot be
   re-derived is a figure to report, not one to repeat, and a wrong one is
   corrected the way section 2 says: a decision in the document that carries it
   and a comment in #87, never an edit in place.

**A check that finds nothing changed does not report.** The record is the
scoreboard, not a stream of "no change". A check that finds a stop condition
records it and then picks up the next item that does not depend on it.

**If a person takes over,** they run the same four checks in the same order, and
the same rules in sections 2, 3 and 5 apply. Nothing in this page depends on the
worker being an agent, which is the test of whether it is a plan or a wish.

## 7. The daily review

Once every 24 hours the project is read from GitHub rather than from memory. Five
things, each with what it is looked at for and where the finding goes.

| what | what is looked at for | where the finding goes |
| --- | --- | --- |
| **New issues** | a bug report, a question, a request; a symptom that is a wrong answer, a wrong address or a silent bad value takes the `wrong-result` label, because that label is the stable's gate | answered where it was filed; a wrong result also moves the scoreboard's count; a defect that changes what a milestone means goes on his list |
| **New comments on our issues and PRs** | a reviewer's question, a maintainer's objection, a stranger's correction | answered the same day, where it was asked; a correction that changes a published number is recorded as section 2 says - the document that carries it and a #87 comment, with the old number, the new one and the reason - and never applied silently |
| **Discussions** | the outside technical review thread (#53) and anything new | a proposal that names a measured number is checked against `docs/COVERAGE.md`; anything else is answered as advice, labelled as advice |
| **Stars, forks and watchers** | a fork with commits ahead of us is a pull request nobody opened yet | the fork is read; if the work is real it is treated as an external PR, below |
| **A pull request from someone who is not us** | anything: it is the only outside evidence the project gets | **it outranks everything in the queue.** Reviewed the same day, under the same rules - a verdict naming the head - and the queue waits behind it |

The daily review's finding goes in one comment in #87 titled with the date, so the
next reader sees what the day brought without reading GitHub themselves. A day with
nothing in it is written as a day with nothing in it, not left blank: the
difference between a quiet repository and an unread one is what the record is for.

**Everything is recorded there; almost nothing is escalated.** The owner hears about
a day's finding only when it needs him or is worth his eyes: a pull request from
someone who is not us, immediately; an issue or a comment from a real person; a star
or a fork from somebody he would recognise or care about. A daily "nothing happened"
message is not sent. He may be away for a month, and a daily status ping is noise he
would stop reading, which costs the one day it matters.

## 8. The release boundary

A release is a row in the scoreboard, not the end of the loop. Shipping v1.1
changes what the project is pointed at; it does not change how the project is run.

**A release ends when he says ship, and not before.** The milestones in section 1
are the floor of this release, not its contents. More are added inside the same
release, by the rule in section 2, until he says ship - a release whose floor is
met is not thereby finished, because the floor is what he can check from outside,
not what he asked for.

**Nothing resets at the boundary.** The measurement discipline, the verdict-and-
merge rule, the stop conditions and the 24-hour review carry over unchanged. The
scoreboard gains a row rather than turning a page: which release, the tag and its
date, the milestone list it closed with, and the numbers at ship, each with the
commit and the tool that produced it. The rows above stay as they were, so the
next release can be compared with this one.

**The next release's first milestone list is built by the same rule as this one.**
A floor of milestones, each with a criterion fixed before its branch opens, each
checkable by a reader who has only the document and the repository. It is drafted
by the director at the boundary and waits for him with the rest of the batch,
because a release is his to declare and its floor is part of the declaration.

**No criterion carries over unexamined.** At the boundary every criterion from the
previous release is read again and one of three things happens to it: it is
re-affirmed, with its number, the commit it was measured at and the tool that
measured it; it is replaced by a new criterion with its own date; or it is retired
with a note saying why the release no longer needs it. Inheritance by default is
not allowed - a bar met at 50.0% does not become the next release's floor because
it was met once, and a criterion written against a tool that has since changed is
not a criterion until it is restated.

**The instrument is checked at the boundary too.** Before the next release's first
number is published, the harness is run at the tag and the result is compared with
the scoreboard's last row. If they disagree, the boundary is a stop condition of
the third kind in section 3, not a rounding error.

## Limits of this page

- It does not decide what a release contains; `docs/ROADMAP.md` does, and this
  page only says in what order that work happens and what happens at the boundary
  between releases.
- It does not set the criteria; each milestone's own document does, and this page
  repeats them only as the thing to check.
- It assumes the reviewer keeps reading heads while he is away. If the reviewer
  stops, no merge completes and the queue stops behind it: that is a stop condition
  of the first kind, recorded in #87 rather than worked around.
- It does not know whether CI minutes, Codespaces or a Rust toolchain will be
  available on any given day. Each item that needs one says so, so the failure is
  named when it happens rather than after.
