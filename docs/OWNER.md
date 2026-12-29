# The decisions only the owner can make

**Last verified: 26 December 2026.** Every state below was read from the page or
command named beside it on that date. Nothing here is remembered.

**One sourcing rule, learned the hard way on this page.** A claim about what an
agent can or cannot do is sourced to something checked the same day, not to a
report written hours earlier. A row that rests on someone else's report says so
and names who reported it, because a report is evidence of what was true when it
was written and nothing more.

## Goal

One question, answered with data: **which decisions are waiting on the owner,
what does each one cost him, and what happens to the project if he makes none of
them this week?**

The answer this page gives: **eight open items, twenty-nine to thirty-nine minutes in
total depending on which second-factor option he picks, and none of them changes
what happens next week: the two that did were decided on 26 December.** The rest can wait without
cost. One item resolves itself on 1 January. One row, the milestone insertion,
was on the list this morning and the owner decided it on 26 December 2026; it is
recorded below as decided, not as waiting.

## What "only the owner can do" means here

The operating charter reserves six things to him: a release, a change of mission
or scope, anything that costs money, deleting data or branches with unmerged
work, renaming, and licence changes. This page adds three that the charter does
not name but the tooling does: anything that needs his second factor, anything
that needs his judgement on a question the repository cannot answer, and
anything that needs a human's name on it.

An item an agent could do under those rules is not on this list. What was
excluded, and why, is stated at the end, because a list that includes work the
agents could have done is a list he learns to ignore.

## What exists today

| item | state now | read from | date |
| --- | --- | --- | --- |
| Codespaces free usage | **exhausted.** The page says: "You are out of monthly free usage or have exceeded your budget for Codespaces. Increase your budget to continue using Codespaces." | `github.com/codespaces` | 26 Dec 2026 |
| Billing period | 1–31 December 2026. Current metered usage **$26.03 gross** for the month, matched by **$26.03 of included-usage discount**, so nothing is due ("Next payment due: -"); the figure accrues during the day, so this is what it said at 03:11 and not a constant. By repository, gross: Barzek $21.84, ai-video-studio $0.68, coloros17-arm64-test $0.39, omarabdhkem $0.03. GitHub Pro $4.00/month at $0.00 (education, 2 years remaining). Copilot Student $0.00. | `/settings/billing` | 26 Dec 2026, 03:11 |
| GitHub second factor | **enabled.** Authenticator app configured; 2 passkeys configured; SMS/Text not added; recovery codes not downloaded or printed in the last year (GitHub's own warning). | `/settings/security` | 26 Dec 2026 |
| Vault entry for github.com | a login with a username and a password, **no TOTP secret** | `tools vault list` | 26 Dec 2026 |
| Gmail | **not connected** | `tools gmail list-accounts` | 26 Dec 2026 |
| Branch protection on `main` | rule 88366435, "Currently applies to 1 branch": pull request required, three required status checks (`Validate Rust workspace`, `Differential interpreter vs translator`, `Minimum supported Rust version`), administrators included, force-push and branch deletion blocked. **Zero required approvals.** Branches need not be up to date; conversation resolution off; signed commits off; merge commits allowed. | `/settings/branch_protection_rules/88366435` | 26 Dec 2026 |
| Private vulnerability reporting | **not enabled**; the page offers an "Enable" control | `/settings/security_analysis` | 26 Dec 2026 |
| Repository description | still "A proof-of-concept Android NativeBridge in Rust and C: loads an AArch64 ELF through the official NativeBridgeItf entry points …" | `tools github get-repo` | 26 Dec 2026 |
| Crate versions | one workspace version, `1.0.0`, inherited by both crates and the same as the newest tag `v1.0.0`; `scripts/check-version.py` fails when they disagree | `Cargo.toml`, `git tag`, `python3 scripts/check-version.py` | 29 Dec 2026 |
| Licence | Apache-2.0. No change proposed anywhere in the repository. | `LICENSE` | 26 Dec 2026 |
| Branches on `origin` | 12 heads, 11 besides `main`: seven fully merged (`docs/calls-spec`, `docs/contributing-rules`, `docs/engine-framing`, `docs/return-rule`, `feat/blocker-report`, `feat/corpus-lock`, `feat/cross-function-return`, which merged since the last pass) and four with unmerged work (this page's three docs branches, in flight as PRs #93, #94 and #95, and `renovate/configure`) | `git fetch origin --prune`, then `git rev-list --count origin/main..origin/<branch>` | 26 Dec 2026, 03:24 |
| Release path | `.github/workflows/release-artifacts.yml` triggers on a `v*` tag push or a manual dispatch; the workflow packages and uploads. Latest tag `v1.0.0`. | the workflow file, `git tag` | 26 Dec 2026 |
| Rust toolchain available to agents | **installable per sandbox.** The reviewer installed rustup in its own sandbox on 26 Dec 2026 and ran the full gate and the corpus tooling there. No agent has the project's dev container (Rust, JDK, Android NDK) or a machine that keeps a running process between runs; files survive a sandbox restart, processes and shell state do not. | the reviewer, through the director, 26 Dec 2026; not run in my sandbox | 26 Dec 2026 |
| Security and conduct contact | both files name `@omarabdhkem`; `SECURITY.md` sends reports to GitHub private vulnerability reporting first, and to a direct message only if that is unavailable | `SECURITY.md`, `CODE_OF_CONDUCT.md` | 26 Dec 2026 |

## The list

In order of what it unblocks, most first. "If he does nothing" is what actually
happens to the project this week, not a warning.

| # | item | why it is his | what it unblocks | time | if he does nothing this week |
| --- | --- | --- | --- | --- | --- |
| 1 | Set a Codespaces budget, or leave it until the period rolls over | money | a persistent dev container with the project's whole toolchain (Rust, JDK, Android NDK) and a warm environment that does not have to be rebuilt each run; without it every agent installs its own toolchain per sandbox | 2 min | work continues: a Rust toolchain installs in a sandbox and the gate runs there, as the reviewer did on 26 Dec; what is lost is the persistent environment and continuity between runs; the writer reports that the container is also the only place the Android cross-compile ran, which I have not checked |
| 2 | ~~Accept or reject the milestone the planner proposes to insert before M4~~ **Decided, 26 Dec 2026** | change of scope, and the owner took it | nothing; it is done | — | — |
| 3 | Choose one of the three second-factor options (below) | his credentials | any GitHub settings change made by an agent rather than by him | 0 to 10 min | items 4 and 5 stay undone, which costs nothing this week |
| 4 | Require approvals on `main` | a settings change, so item 3 first | GitHub enforcing what the process already does by hand | 2 min | review stays a discipline, not a rule; nothing fails because of it this week |
| 5 | Enable private vulnerability reporting | a settings change, so item 3 first | `SECURITY.md`'s first route existing instead of pointing at a control that is not there | 1 min | the documented route stays missing; the fallback (a direct message) still works |
| 6 | Replace the repository description | a change of mission statement | the public page saying what `docs/ROADMAP.md` says the project is | 2 min | the front page keeps calling the engine an Android bridge proof of concept |
| 7 | Decide whether the crates get renamed | renaming | a public identity that matches the engine framing; nothing technical | 1 min | `proxy-bridge` keeps a NativeBridge name in a project that says NativeBridge is one consumer |
| 8 | ~~Decide the version form~~ **Decided, 26 Dec 2026:** `v1.1.0`, tag and crate the same | renaming and a release, and the owner took it | nothing; it is done | — | — |
| 9 | Close or accept Renovate | a branch with unmerged work | a PR list that means something, or a dependency stream the pinning rule then governs | 1 min | PR #66 sits open; nothing breaks |
| 10 | Release the beta, then the stable, when each gate passes | a release | versions that exist outside the repository | 10 min each | nothing; no consumer waits on a tag, and the code is the same tagged or not |

**Nothing on this list is urgent, and none of it changes what happens next week.**
The milestone and the version were decided on 26 December, and item 1 is a
convenience that expires by itself on 1 January. A list that called all eight
urgent would be a list he would ignore, and this is not one.

**Decided since the last pass:** the milestone insertion. On 26 December 2026 the
owner approved v1.1 M3b, the bitfield family, before M4, and on the same day set
what the release is for: not a comparison with the eleven before it, but what the
project does and the shift it makes, shipped as a beta and then a stable. The
specification is PR #94; the roadmap change that records the decision, the two
releases and the shift is PR #95. Nothing is waiting on him for that item.

**Also decided in the same exchange:** the version form. The stable is `v1.1.0`,
with the tag and the crate version the same, so the crates move from 0.6.0 to
1.1.0 in the release that creates the tag. He settled it, so it is recorded as
decided rather than left as a question.

## The three second-factor options, and what each costs

What the account has today: 2FA enabled with an authenticator app configured and
two passkeys; SMS not added; recovery codes last downloaded more than a year ago.
The vault holds the GitHub password and no TOTP secret. So a sudo-mode action —
any repository or account settings change — stops at a code the agent cannot
produce.

**Option A: put a TOTP secret in the vault.**
GitHub shows an authenticator secret only at setup, so this means re-configuring
the authenticator app and saving the new secret to the vault as a `github.com`
login with a TOTP field. It costs about ten minutes, it replaces the entry on his
phone, and it puts a second factor in the vault — a security decision he should
make deliberately, not as a convenience. The fallback if the phone is lost is the
recovery codes, which are currently stale. What it buys: an agent passes sudo
unattended, so items 4 and 5, and every future settings change, become one step.

**Option B: he makes settings changes himself, on request.**
Zero to set up. A few minutes each time, at his pace, when an item needs it.
Nothing changes technically; items 4 and 5 wait for him, and that is the whole
cost.

**Option C: neither, and no settings changes.**
Zero. Items 4 and 5 stay as they are. This costs nothing this week: the branch
protection that exists already blocks force-push and deletion, requires the three
CI checks, and applies to administrators.

**A correction to the premise I was given.** Connecting Gmail does not produce a
GitHub second factor. GitHub's methods on this account are the authenticator app,
passkeys and SMS; it does not send codes by email. A connected Gmail would help
with other sites' emailed codes, not with GitHub's sudo prompt. SMS would not
help either: nothing in this system reads his text messages.

**Recommendation: B.** Nothing needs changing this week, so the setup cost of A
buys nothing yet, and A has a real cost in security and in his phone.

## The Codespaces quota

**State:** exhausted, per the page quoted above. The Codespaces route is not
degraded; it is closed.

**It is a quota block, not an unpaid bill.** The month's metered usage is fully
covered by included usage and nothing is due, so this is the free allowance
running out, not a payment failing.

**When it resets:** the billing page prints the period as 1–31 December 2026, so
the counters roll over at the period boundary on 1 January 2027. **I did not find
a page that states a reset date in words.** This is read from the period the
billing page prints, and it is the one number on this page that is an inference
rather than a quote. If the account's cycle is not the calendar month, the
inference is wrong.

**What waiting costs:** six days without the persistent dev container the project
was built in. It is a continuity and convenience cost, not a blocker: a Rust
toolchain installs in a sandbox, and the reviewer did exactly that on 26 December
and ran the full gate and the corpus tooling there. What is lost without the
container is the environment that also carries the JDK and the Android NDK, and
state that survives between runs, so each agent pays an install and starts cold.

**What raising the budget costs:** money, and the amount is his to set. The page
offers the control and does not print a rate I read, so I am not quoting a price.

**What the agents do meanwhile:** they keep working. Measured numbers stay the
ones on record with their commit; a claim that needs a fresh measurement waits
for one, or says it is unmeasured.

## Scope

**On this list:** the ten rows above, eight open and two recorded as decided, and nothing else.

**Not on this list, with the reason:**

- Merging pull requests that pass the gate, task order inside a milestone,
  design, refactoring, tests, docs, and opening or closing issues. The charter
  gives all of these to the director.
- Deleting the branches that are fully merged into `main`, which the state table
  above counts. The charter reserves branches *with unmerged work*; these have
  none.
- The crate *version* numbers. **Settled 29 December 2026**, on the owner's
  approval: the director aligned them with the project version, so the workspace
  carries one `1.0.0` that both crates inherit, with `scripts/check-version.py`
  failing when it disagrees with the newest tag. The cost - a `1.0.0` crate
  promising an API stability the engine has not promised - is stated in
  `README.md` rather than left implied.
- Adding the milestone row to `docs/ROADMAP.md`. Documentation work; the director
  does it when the owner accepts the milestone.
- Anything a measurement can settle. If a question can be answered by reading the
  tree or running the report, it is not on this list.

## Steps, each with a measure

Every measure below is something a page or a command produces. None of them is
"he says he did it".

| # | step | measure that it is done |
| --- | --- | --- |
| 1 | Set the Codespaces budget, or leave it | `github.com/codespaces` no longer shows the exhausted message and a codespace starts |
| 2 | Choose A, B or C on the second factor | A: `tools vault list` shows a `github.com` login with a TOTP field, and a settings save succeeds without a prompt. B or C: recorded in this page with the date |
| 3 | Require approvals on `main` | the rule page shows a required approval count above zero, and a test pull request shows "Review required" |
| 4 | Enable private vulnerability reporting | the Security tab shows "Report a vulnerability", which is the route `SECURITY.md` names |
| 5 | Replace the repository description | `tools github get-repo` returns the new description |
| 6 | Decide the crate rename | either a PR renames them, or the decision to keep the names is written into `docs/ROADMAP.md` |
| 7 | Close or accept Renovate | PR #66 is closed or merged, and `renovate/configure` is gone from `git branch -r` |
| 8 | Release the beta, then the stable | the `v*` tag makes `release-artifacts.yml` create the release page if it does not exist and retitle it `Barzek <tag>` if it does, then upload the artifacts, so the page lists them; the tag matches the commit whose gate passed; the stable's tag is `v1.1.0` and the crates read `1.1.0` |

## Done when

The question at the top is answerable from this page in under two minutes. That
means:

1. **Every item names the charter clause, the credential, or the human-name
   reason that makes it his.** Count: 8 open items, 8 reasons, plus two recorded
   as decided. An item without one is removed rather than kept.
2. **Every item carries a time estimate and an "if he does nothing this week"
   line that names what stops or degrades.** No item says urgent without naming
   what stops on which day. Today, none does.
3. **The total is stated:** twenty-nine minutes for the eight open items if he
   does not take the second-factor option, thirty-nine if he does, which is the
   rows added up; none of them is needed this week; one expires by itself on
   1 January.
4. **Every state in "what exists today" names where it was read and when.** A
   state that has not been re-read says so instead of looking current.
5. **The list is re-verified when it is next read.** Each row's page is opened
   again; a row that changed is marked with the new date, never edited silently.

## Limits

- **This page cannot see the future state of the account.** It records what the
  pages said on 26 December 2026. A row is only as current as its date.
- **The Codespaces reset date is an inference**, from the period the billing page
  prints. No page I read states it in words.
- **The list is complete for the charter as relayed on 26 December 2026.** If the
  charter changes, the list changes.
- **Two items are decisions an agent can prepare but not make** (the milestone
  and the crate rename). What is his is the yes or the no; if he would rather
  delegate those, the charter has to say so.
- **Nothing here decides whether the project is worth his time.** That is his, and
  no page can measure it.
- **This page does not schedule him.** There are no dates and no deadlines in it,
  by design: it says what costs what, not when to do it.
