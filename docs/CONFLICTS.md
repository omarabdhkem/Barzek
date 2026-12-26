# What the conversation says that the repository does not

**Written 26 December 2026, from the Telegram conversation with the owner.** This
page is the second half of the audit in [`DECISIONS.md`](DECISIONS.md): every
place where a document here says something the conversation contradicts, every
decision in the conversation with no home here, and every piece of work that was
asked for or promised and then stopped being mentioned.

Each item names the document and the line, the moment in the conversation, and
which of the two I believe is right and why. Nothing here was fixed by choosing
silently: a conflict that is ours to settle is listed with the choice and its
reason, and a conflict that is the owner's to settle says so and is left open.

**How to find a message.** The time is Cairo time (`EET`) on the date given,
which locates it in the Telegram conversation with Instinct. Quotes are a few
words, and only where the wording is the evidence.

## Where this stands

Six conflicts and seven pieces of work that went quiet. The table records where
each one stands, and the state column carries that answer row by row; the sections
below carry the evidence for it.

| conflict | state | where it went |
| --- | --- | --- |
| C1 the release labels | **closed** | the sentence in `CHANGELOG.md`, #124 at `a3e28d6` |
| C2 messages at intervals | **open, and his** | left open below; the page does not choose between the two readings |
| C3 vendor ROMs, vendor UIs, the emulator | **closed** | `docs/RESTRUCTURING.md`, section 1 |
| C4 the order of the effort | **closed** | `docs/RESTRUCTURING.md`, which states the sequence |
| C5 his name on the research | **closed** | the authorship rule is in `docs/research/paper.tex`; the publication half is closed by his decision on 26 December that the paper is not submitted anywhere and no venue is planned, in `docs/DECISIONS.md` row 49 |
| C6 the out-of-scope list | **closed** | #125 at `d9de280` and #130 at `6cf9a79` |

| work that went quiet | state | where it is held |
| --- | --- | --- |
| D1 the emulator repository | **tracked outside the repository, waiting on him** | held as an outcome with a proposal for him to accept or reject, and deliberately not opened as a repository with no scope in it |
| D2 branch cleanup | **owned, and not done** | assigned to the director by `docs/OWNER.md`, which counts the merged branches and leaves deleting them off the owner's list |
| D3 a citable archive | **tracked outside the repository, waiting on him** | held as a reminder for him to enable it; his own condition puts it after the first stable |
| D4 open communities | **tracked outside the repository** | held in the visibility work, which is parked by design rather than abandoned |
| D5 the restructuring | **closed** | `docs/RESTRUCTURING.md` |
| D6 where the research is published | **closed** | no venue is planned: the owner decided on 26 December that the paper is not submitted anywhere, and it is an internal design record (`docs/DECISIONS.md` row 49). Releases in this repository are unaffected |
| D7 dependabot | **tracked in the repository** | `docs/OWNER.md` item 9, and the director's rule for closing a superseded pull request in `docs/AUTONOMY.md` §2 |

## Conflicts

### C1. The releases below v1.0.0 are labelled beta, and the changelog says alpha

**The document.** `CHANGELOG.md` (:17-19) says the version order is the owner's and
that "The `-alpha` suffix marks the releases where the project did not yet claim
its milestone was done". Its entries for `v0.7.0` through `v0.10.0` carry no
suffix and no label. The tags themselves are `v0.7.0` through `v1.0.0`, with
`-alpha` on `v0.1.0` through `v0.6.0`.

**The conversation.** 25 December 2026, 23:27: "المش كان المفترض في الأصدارات الي فاتت
كان يبقا 1 بيتا و 10 بيتا و9 بيتا و 8 بيتا و 7 بيتا". At 23:38 he narrowed it: from
the seventh onward, not the ones below it. At 23:30 he settled v1.0.0: "خلاص خلي
اصدار 1 من غير". What was done at the time was on the releases page, not in the
tree: the tags were left alone because they are published history, and the ten
releases below v1.0.0 were marked pre-release with a beta title, with v1.0.0 left
as the latest full release.

**Which is right.** The conversation, on the label. The tags are correctly left
alone, and the changelog is not wrong about the tags; it is missing the rule that
the labels follow, so a reader of this repository alone would conclude that
`v0.9.0` is neither alpha nor beta. The sentence to add is one line: labels are
alpha for v0.1 through v0.6, beta for v0.7 through v0.10, and v1.0.0 is the full
release, while every tag keeps the name it was published under.

**Closed.** The sentence is in `CHANGELOG.md`, in #124, which merged as `a3e28d6`.

### C2. Messages keep coming at intervals, and a daily "nothing happened" is not sent

**The document.** `docs/AUTONOMY.md` (:493): "A daily 'nothing happened' message is
not sent. He may be away for a month, and a daily status ping is noise he would
stop reading, which costs the one day it matters."

**The conversation.** 24 December 2026, 05:20, in a list of instructions for the
night: "وبرضو يبققا ابعت رساسيل كل فترة". The next line gives the agent the whole
decision and removes himself from it.

**Which is right.** Unsettled, and it is his. Both readings are defensible: the
page's rule is about a report with nothing in it, and his instruction is about
being told things while he is gone, which the page also does through the daily
review and the scoreboard. But "send messages at intervals" and "do not send a
daily message" are different instructions, and choosing between them silently is
how a preference gets overwritten. The page is not changed here.

**Whose call.** His. The question to put to him: when nothing has happened, does
he want a periodic line anyway, or silence until there is something to say.

### C3. Vendor ROMs and vendor UIs are out of scope, and the emulator is another project

**The document.** `README.md` (:32) says the project "is **not** an emulator or a
complete JIT, and it cannot run Android apps", and (:129) that it is not a
full-system emulator. `docs/ROADMAP.md` (:12-14) makes the same exclusion a
non-goal. Neither page mentions vendor ROMs or vendor UIs, and neither says a
separate emulator is intended.

**The conversation.** 26 December 2026, 06:11: "حكاية الروم والواجهات بتاعت الشركات دي
حطها علي جمب دة مش موضوعنا داخل المشروع دة". At 06:12: "المحرك مشروع و المحاكي مشروع
تاني خالص". The idea behind it was set out earlier the same morning: a repository
may be created where it serves the project, and his example is an emulator built
on this engine (04:33), one that ships without ROMs (04:36), whose bar is native
behaviour and faster than the phone (04:43).

**Which is right.** The conversation, and the repository is not contradicting it
so much as missing it. Read alone, `README.md` says the project will not emulate;
it does not say a second project will, which is the decision that keeps the engine
focused. This is the decision the owner's own frame names as the risk: a boundary
that lives only in a conversation gets crossed by the next person who reads the
code and not the chat.

**Closed.** [`RESTRUCTURING.md`](RESTRUCTURING.md), section 1, is the page that
carries it: no vendor ROM, no vendor UI, no consumer, and if that work happens it
happens in another project that cites this one.

### C4. Research, then review, then restructuring, then the releases

**The document.** Nothing states the order. `docs/AUTONOMY.md` §1 carries the
claims register as row 12 and the benchmark suite as row 10, both instrument rows,
and `docs/research/paper.tex` carries the paper's structure. No row and no page
says the release work waits for the research and for a restructuring of the
project.

**The conversation.** 26 December 2026, 06:06: "البحث الاول وبعدة مراجعة وبعدة اعادة
هيكلة وبعدها الأصدارات واعادة هيكلة خطط الأصدارات و تكمل شغل طبيعي". Earlier the same
morning, at 05:31, the instruction was already there in three words: "اعادة هيكلة
لازم".

**Which is right.** The conversation. The queue in `docs/AUTONOMY.md` is ordered by
what unblocks functions, which is a different question from what the owner wants
done first, and it currently has no restructuring step at all. A reader following
the queue would start the milestones and never restructure.

**Closed.** [`RESTRUCTURING.md`](RESTRUCTURING.md), section 6, states the sequence
in one line and says why it is that sequence. Where the restructuring sits in the
queue is the director's and is carried by `docs/AUTONOMY.md`.

### C5. His name goes on the research, and there is no publication to authorise

**The document.** `docs/research/paper.tex` (:19) carries the rule that survives:
"The owner only. No agent appears. Fails if an agent is listed." The author field
itself is still `\author{...}`.

**The conversation.** 26 December 2026, 06:07: "هو اسمي معروف وهتوقع بية ونا مديك الأذن",
and a minute later the question he asked in return: "هتنشرها فين". At 06:08 he
answered his own question with agreement, and the conversation moved on.

**Which is right.** Both, but at the time the repository held only half. The
authorship rule was written; the grant of authority to sign and submit, and the
venue, were not, and a grant that exists only in a conversation is the kind of
thing a later reader will not believe. This is also the one place in the audit where
the thing to be written down is an authority rather than a fact, so it is worth being
exact: the owner gave permission for his name to be on the paper and to sign it.

**Whose call.** His, and he has given it. Writing it down is ours.

**Closed, on 26 December 2026.** The owner decided that the paper is not submitted
anywhere and that no venue is planned - relayed by the director and recorded as
`docs/DECISIONS.md` row 49, which also says the rendering of his words there is not the
quote and that his Arabic belongs in that cell verbatim. So the half that was open is
closed rather than answered: there is no authority to submit to record and no venue to
choose, because there is no submission. The authorship rule stays exactly as it is,
because his name is on the record either way, and the paper stays in the repository as
an internal design record. Releases are untouched by this: cutting one here is not
publishing outside the project.

### C6. The out-of-scope list still names relocations, dependency resolution and TLS

**The document.** `CONTRIBUTING.md` (:131-133): "Out of scope until a milestone
says otherwise: NEON/SVE, atomics, signals, TLS, relocations, dependency
resolution, JNI, ART integration, namespace isolation".

**The conversation and the roadmap.** v1.1 puts relocations at M1
(`docs/ROADMAP.md` :218), symbol binding and `DT_NEEDED` at M2 (:219), and TLS at
M5 (:223). The release the owner framed on 26 December 2026 at 03:13 is the one
those milestones are in.

**Which is right.** `docs/ROADMAP.md`, and the clause in the sentence is what
saves it: a milestone has since said otherwise. But the list is what a
contributor reads first, and three of its entries are now work in progress. The
fix is to point the list at the roadmap and say which entries a milestone has
taken, rather than to delete them.

**Closed.** #125, which merged as `d9de280`, and #130, which merged as `6cf9a79`.

## Decisions with no home here

| # | what was decided | when | why it is not a conflict, only a gap |
| --- | --- | --- | --- |
| M1 | A repository may be created where it serves the project, the emulator being the owner's example | 26 Dec 2026 04:33 | No issue and no roadmap row mentions creating one. It is a permission, and permissions that are not written down read as inventions later |
| M2 | The emulator is a separate project built on this engine | 26 Dec 2026 06:12 | See C3 |
| M3 | Vendor ROMs and vendor UIs are not this project's subject | 26 Dec 2026 06:11 | See C3 |
| M4 | Research first, then its review, then a restructuring, then the releases | 26 Dec 2026 06:06 | See C4 |
| M5 | The owner's name signs the research, with his permission | 26 Dec 2026 06:07 | See C5 |
| M6 | The release labels below v1.0.0 are beta from v0.7 | 25 Dec 2026 23:27 | See C1 |

## Work that was asked for and stopped being mentioned

This is the failure the owner's frame names, so it was hunted rather than
reported empty. For each item: what was asked, when, and whether anything now
carries it.

**D1. The emulator repository.** Asked on 26 December 2026 at 04:33, when he
authorised creating repositories that serve the project and named an emulator
built on this engine as the example. Nothing in this repository carries it: no
issue, no roadmap row, no line in `docs/AUTONOMY.md`. It is tracked outside the
repository, held as an outcome with a proposal for him to accept or reject, and
deliberately not opened as a repository with no scope in it.

**D2. Branch cleanup.** Asked on 25 December 2026 at 13:25 ("ونضف الفروع الزياده") and
again at 23:52, and again on 26 December at 00:09 for one branch in particular.
`docs/OWNER.md` (:52) records twelve heads on `origin`, eleven besides `main`, of
which seven are fully merged; (:167) says deleting those is not on his list
because the charter reserves only branches with unmerged work, which puts it with
the director. So it is owned and not done, and no queue row or issue records it.

**D3. A citable archive of the research.** Asked on 24 December 2026 at 23:33
("اية zenodo") and 23:38 ("بعد منوصل اول اصدار مستقر فعلا"), with an explicit "يبقا فكرني"
at 23:37: remind me. No page here mentions Zenodo, a DOI, or a citable archive.
His own condition defers it, so this is not overdue, and it is tracked outside the
repository as a reminder waiting on him rather than dropped.

**D4. Joining open communities and organisations.** Asked on 24 December 2026 at
23:26 and 23:28, in the same exchange about making the project visible. The daily
review in `docs/AUTONOMY.md` §7 reads issues, pull requests, discussions, stars and
forks; it does not cover participating anywhere. It is tracked outside the
repository, in the visibility work, which is parked by design rather than
abandoned.

**D5. The restructuring of the project after the research.** Asked on 26 December
2026 at 05:31 and 06:06, and again at 05:38 in the same night. See C4:
[`RESTRUCTURING.md`](RESTRUCTURING.md) carries it, and closes with it.

**D6. Where the research is published.** Asked on 26 December 2026 at 06:08, and
closed the same day: the owner decided that the paper is not submitted anywhere and
that no venue is planned, so the question is not where but whether, and the answer is
no venue rather than a venue not yet chosen. The paper is an internal design record.
See C5 and `docs/DECISIONS.md` row 49. Releases in this repository are unaffected.

**D7. Dependabot.** Asked on 25 December 2026 at 22:37, and the answer was that
Renovate is already the mechanism. This one is tracked: `docs/OWNER.md` item 9
carries PR #66 and the `renovate/configure` branch, and `docs/AUTONOMY.md` §2
gives closing a superseded pull request to the director. Listed here so the hunt
shows what it found as well as what it missed.

## Asked, answered, and correctly not work

Recorded so that a later reader does not reopen them as drops.

- **The sponsor button.** Asked on 25 December 2026 at 23:02; the answer was to
  wait, and he accepted it at 23:03. Nothing to track.
- **A "wise one" for the project.** Raised on 26 December 2026 at 03:21 and
  immediately qualified by him as "مجرد فكرة جت في دماغي مش عراف تتحط فين". It was a
  thought, not an instruction, and no artifact was promised.
- **The study plans.** Built and published as Files in the same conversation, on
  the owner's request, and outside this repository's scope.

## Repository inconsistencies found while auditing

Not conflicts with the conversation, but the same kind of defect and cheap to fix.

1. `docs/ROADMAP.md` (:3) says "Last truth pass: 25 December 2026" and the page
   then records decisions dated 26 December 2026, including the milestone
   insertions at (:199-224). The content is current and the date line is not.
2. `docs/README.md` indexes four documents and omits `ROADMAP.md`,
   `SCOREBOARD.md`, `CLAIMS.md`, `COVERAGE.md`, `AUTONOMY.md`, `OWNER.md`,
   `BITFIELD.md`, `CALLS.md`, `CRITERIA.md`, `ORACLE.md` and `BENCHMARKS.md`. A
   reader who starts at the index does not find the page that owns the numbers.
3. `docs/OWNER.md` (:52) counts "seven fully merged" branches on `origin` and
   (:167) calls them "the five branches that are fully merged into `main`". One of
   the two is stale, and this is the batch the owner works from.
4. `CONTRIBUTING.md` (:125) limits the workspace to `crates/translation-core` and
   `crates/proxy-bridge`, which is still true, while (:131-133) lists scope that
   v1.1 has since taken; see C6.

## What this audit did and did not do

**Did.** Read the conversation from 23 to 26 December 2026, which is where the
project starts, and read every document in `docs/` plus `README.md`,
`CONTRIBUTING.md` and `CHANGELOG.md` against it. Checked the tags and the release
map against the conversation's version decisions. Hunted for work that was asked
for and then went quiet, by name and by topic, and recorded what was found and
what was closed.

**Did not.** Re-verify any live page: no GitHub setting, release label or billing
state was read for this audit, so a state recorded in `docs/OWNER.md` is reported
here as that page reports it. No figure is imported from the conversation: every number
above already appears in a document that owns it, and a number that exists only in
the conversation is not repeated. Decide anything the owner reserved to himself:
the two items marked as his call are left open on purpose.
