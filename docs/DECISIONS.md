# Decisions, and where each one lives

**Written 26 December 2026, from the Telegram conversation with the owner.** One
row per decision, each with the date it was taken, the moment in the conversation
it came from, and the place in this repository that now carries it. A decision
with no place here is listed in [`CONFLICTS.md`](CONFLICTS.md) instead, because a
ledger that quietly filled the gaps would hide the gaps.

**How to check a row.** Every row names a message by its date and time in Cairo
(`EET`), which is enough to find it in the Telegram conversation with Instinct.
Quotes are a few words only, and only where the wording itself is the evidence.

**What this page is not.** It is not a plan and it is not a schedule. It records
what was decided and where the decision is written. It carries no figure that is
not already in a document that owns that figure, and no date that is a promise:
the dates here are when something was said, not when something will land.

## The project itself

| # | date (EET) | decision | came from | where it lives |
| --- | --- | --- | --- | --- |
| 1 | 23 Dec 2026 16:15 | The project is an engine, and the plan is written into the repository as an issue for the agent to work from | "المشروع هيكون محرك بس ... حط الخطة في رسالة على المستودع" | `docs/ROADMAP.md`, "What Barzek is" (:16-66); the plan itself was issue #18, closed, and its content is in `docs/ROADMAP.md` |
| 2 | 23 Dec 2026 16:51 | The owner does the organising, not the heavy work; the heavy work is done by agents | "الشغل الثقيل مش انتا الي تعمله ... خلي الشغل كلو ايجنتس" | `CONTRIBUTING.md`, "How this project is organised" (:210-232) |
| 3 | 23 Dec 2026 16:52 | The owner's own role is managing, following up and organising | "انتا مهمتك إدارة ومتابعة وتنظيم" | `docs/AUTONOMY.md` §1 and §2, where the director owns the queue and the merge |
| 4 | 23 Dec 2026 16:54 | The repository is open source for the community | "المستودع او المشروع دة مفتوع المصدر للمجتمع" | `LICENSE` (Apache-2.0), `README.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md` |
| 5 | 23 Dec 2026 16:58 | A release ships clean source: no agent tooling, no scaffolding, nothing that was only used to build it | "يكون ملفات المصدرة نظيفة" | `.github/workflows/release-artifacts.yml`; `CONTRIBUTING.md`, "Pull requests" (:236-250); the v0.4.0-alpha release page records the curated bundle |
| 6 | 23 Dec 2026 17:15 | The agent builds itself helper agents and runs work in parallel | "تعرف تعمل لنفسك ايجنت س مساعدين ليك" | `docs/AUTONOMY.md` §1 (the queue) and §6 (what wakes the loop); `CONTRIBUTING.md`, "How this project is organised" |
| 7 | 23 Dec 2026 17:48 | The goal is a new, very fast engine: compete, compare, learn from the engines that exist | "احنا بنعمل حاجا جديدة وقوية وسريعة جدا ده هدفنا وننافس ونقارن" | `README.md`; `docs/ROADMAP.md`, "The shift, and the number that has to exist to prove it" (:385-419); `docs/BENCHMARKS.md` |
| 8 | 23 Dec 2026 22:05 | No visible AI fingerprint in the repository: the prose is cleaned and the code passes a filter | "المشروع كلة باين ان فية بصمة الai مش عاوز دة يبان" | `CONTRIBUTING.md`, "Rules for engine changes" (:138-167), especially "Claims follow code"; the validation gate (:28-57) |
| 9 | 23 Dec 2026 22:27 | The agent is the director and acts as the owner would | "انتا المدير الأن وكأنك صاحب المشروع" | `docs/AUTONOMY.md` §2; `docs/OWNER.md`, "What 'only the owner can do' means here" (:25-36) |
| 10 | 24 Dec 2026 02:45 | Standing grant of authority: handle crises, decide, treat the project as your own | "وليك كل الصلاحيات ... اتعامل انه مشروعك" | `docs/AUTONOMY.md` §2 (decided by the agents) and §5 (what will not happen); `CONTRIBUTING.md` (:206-208) |
| 11 | 24 Dec 2026 02:56 | The project's standard is guarantee and quality: clean work, not just working work | "اهم حاجا يكون المشروع ضمان وجودة وحاجا نضيفة" | `CONTRIBUTING.md`, the validation gate and the merge rules (:28-206); `docs/TESTING.md` |
| 12 | 24 Dec 2026 05:18 | Work continues past the current milestone; there is no end point | "مش لحد m4 وما بعدة وما لانهاية" | `docs/AUTONOMY.md`, "The queue does not end at its last row" (:300-310), and §8 |
| 13 | 25 Dec 2026 22:53 | The project is not an Android project; Android is one consumer of the engine | "لا محني فعلا مش هدفنا اندرويد بس" | `README.md`; `docs/ROADMAP.md`, "What Barzek is" (:16-66) and "Does the engine depend on Android today?" (:28-66) |
| 14 | 25 Dec 2026 22:54 | The project is named Barzek | "اسم برزخ" | `README.md`; `CHANGELOG.md`, "Unreleased" (:25-27) |

## The release ladder

| # | date (EET) | decision | came from | where it lives |
| --- | --- | --- | --- | --- |
| 15 | 23 Dec 2026 22:04 | v0.5 and v0.6 are alpha | "تمام خليهم الفا ال٥ و ال٦" | `CHANGELOG.md` (:17-19); tags `v0.5.0-alpha`, `v0.6.0-alpha` |
| 16 | 24 Dec 2026 02:48 | Versions run in order and no number is skipped: 5, 6, 7, 8, 9, then 1.0 as the first complete release | "لا متنطش في الأصدارات" | `CHANGELOG.md` (:17-19, "with no number skipped"); `docs/ROADMAP.md`, "Release map" (:118-139) |
| 17 | 24 Dec 2026 02:49 | Every release carries large changes; the release plan is a plan of big moves, not of patches | "كل اصدار يكون في وبيعمل تغيرات كبيرة جدا" | `docs/ROADMAP.md`, "Release map" and "v1.1" (:118-160) |
| 18 | 25 Dec 2026 23:27 | The releases before v1.0.0 are betas, not alphas: v0.7 through v0.10 | "المش كان المفترض في الأصدارات الي فاتت كان يبقا 1 بيتا و 10 بيتا و9 بيتا و 8 بيتا و 7 بيتا" | The published release labels only. `CHANGELOG.md` (:17-19) does not carry it; see `CONFLICTS.md` C1 |
| 19 | 25 Dec 2026 23:30 | v1.0.0 keeps no suffix: it is the full release, and the ladder below it is the beta run | "خلاص خلي اصدار 1 من غير" | `CHANGELOG.md` (:48-54); the v1.0.0 release page |
| 20 | 25 Dec 2026 23:38 | The alpha suffix stays on v0.1 through v0.6, which are genuinely alpha | "لا انا قلت ال6 الي بعد السادس من اول السابع" | The published release labels only; `CHANGELOG.md` (:17-19) records the tag suffix but not the label rule. See `CONFLICTS.md` C1 |
| 21 | 25 Dec 2026 23:48 | Fewer releases with more in each: v1.1 is one large release, not a trail of small ones | "مش عاوزين نزود ونعمل اصدارات كثير ... نختصر كل اصدار يكون فية حجات كتير وكبيرة" | `docs/ROADMAP.md`, "v1.1: from a subset to a real library" (:140-160) and "One release, two tags" (:229-232) |
| 22 | 25 Dec 2026 23:50 | The milestones inside the release are ordered the way M1 and M2 were, in sequence | "لاكن بترتيب زي ماكنت بتعمل m1 m2" | `docs/ROADMAP.md`, the milestone table (:216-227); `docs/AUTONOMY.md` §1 |
| 23 | 26 Dec 2026 03:13 | This release is the largest so far: everything gets built inside it, and it doubles the eleven releases before it | "الاصدار دة يشكل كل حاجا هيكون اكبر اصدار" | `docs/ROADMAP.md` (:140-160, "the floor of v1.1 rather than the whole of it") |
| 24 | 26 Dec 2026 03:16 | Two tags, not two releases: a beta, then a stable cut from the same release | "هيكون منه اصدارين ... بيتا و بعد كدة هنطلع نسخة منه مستقرة" | `docs/ROADMAP.md`, "One release, two tags: `v1.1.0-beta`, then `v1.1.0`" (:229-241) |
| 25 | 26 Dec 2026 03:18 | Three-part versions (`1.1.0`), not four | "هيكون ثلاث خانات" | `docs/ROADMAP.md` (:233-235); `docs/OWNER.md` (:71, :87-90) |
| 26 | 26 Dec 2026 03:20 | The two names are `1.1.0-beta` and `1.1.0` | "1.1.0بيتا / 1.1.0" | `docs/ROADMAP.md` (:229-241) |
| 27 | 26 Dec 2026 03:33 | The beta is not yet the shift; the shift is what the stable has to show | "بس كدة في الاصدارين دول مفيش نقلة كبيرة" | `docs/ROADMAP.md`, "The split has a meaning, not a date" (:243-259) |
| 28 | 26 Dec 2026 03:42 | More milestones are added inside the same release, before it ships, rather than in a later release | "هتزود بعدة خطط كمان داخل نفس الأأصدار بهدف تقليل الأصدارات" | `docs/ROADMAP.md` (:150-160, and "A fourth was added on 26 December 2026"); `docs/AUTONOMY.md` §2, "A new milestone is added to the queue" |
| 29 | 26 Dec 2026 03:45 | The stable is the beta plus the fixes the beta exposed: same release, more engine, defects closed | "المستقر هو نفسة البيتا بس بعد عدة مراحل" | `docs/ROADMAP.md`, "The stable is the beta plus what lands after it, plus the fixes" (:251-259) |
| 30 | 26 Dec 2026 03:54 | After one release ships, the next runs by the same system | "ولو خلاص خلص الأاصدار ... تدخل في الي بعدة بنفس النظام" | `docs/AUTONOMY.md` §8, "The release boundary" |
| 31 | 26 Dec 2026 06:25 | The stable contains more than the beta and is the main release | "وبعد البيتا اصدار مستقر الي هيكون اكبر وبيضم اكتر من البيتا" | `docs/ROADMAP.md` (:236-259) |

## Scope: what the engine is, and what belongs to another project

| # | date (EET) | decision | came from | where it lives |
| --- | --- | --- | --- | --- |
| 32 | 26 Dec 2026 06:11 | Vendor ROMs and vendor UIs are set aside: they are not this project's subject | "حكاية الروم والواجهات بتاعت الشركات دي حطها علي جمب دة مش موضوعنا داخل المشروع دة" | `docs/RESTRUCTURING.md`, section 1, which is the page that names them; `README.md` (:32) and `docs/ROADMAP.md` (:12-14) carry the exclusion it rests on |
| 33 | 26 Dec 2026 06:12 | The emulator is a separate project built on this engine; the engine is one project and the emulator is another | "المحرك مشروع و المحاكي مشروع تاني خالص" | `docs/RESTRUCTURING.md`, section 1: if that work happens it happens in another project that cites this one |
| 34 | 26 Dec 2026 04:33 | Repositories may be created where they serve the project; the owner's example is an emulator built on the engine | "تقدر تنشئ مستودعات فيما يتماثل مع مصلحة المشروع ... محاكي خاص بينا مبني علي المحرك" | Not in this repository, by design: held outside it as an outcome with a proposal. See `CONFLICTS.md` D1 |
| 35 | 26 Dec 2026 04:36 | The emulator is imagined without ROMs: it does the job when you install something onto it | "محاكي فقط بدون اي رومات" | Not written anywhere; it is the shape of the project #33 describes, in `docs/RESTRUCTURING.md`, section 1 |
| 36 | 26 Dec 2026 04:43 | The bar for the emulator is native behaviour, faster than the phone it came from | "التحدي هو انة يشتغل بشكل اصلي تماما واسرع من الهاتف نفسة" | `docs/AUTONOMY.md` (:263-266) records the owner's speed goal for the product as a claim the project cannot yet support; the emulator half is not recorded |

## The corpus, the order of the work, and the research

| # | date (EET) | decision | came from | where it lives |
| --- | --- | --- | --- | --- |
| 37 | 26 Dec 2026 05:27 | The corpus rule, with its amendments: two distributions, twenty libraries each by size, the criterion written before any measurement, every bias named in the limits | "كلو تمام صح", approving the terms set out in the exchange from 05:20 to 05:27 | `docs/COVERAGE.md`, "Corpus" (:77-107) and "Limitations of the corpus" (:108-153); `scripts/select-corpus.py`, `scripts/corpus-2.lock`, `scripts/corpus-exceptions.md` |
| 38 | 26 Dec 2026 05:27 | A sole count is what justifies the order of the work; a greedy marginal is a sequence and cannot be the reason for that sequence | the same approval, after the exchange on the bitfield's sole count against the greedy table | `docs/ROADMAP.md` (:184-198, the argument in `sole` at :188-190); `docs/BITFIELD.md` (:36-50); `docs/SCOREBOARD.md` §2c (:137-148) |
| 39 | 26 Dec 2026 06:06 | The order of the whole effort: research, then its review, then a restructuring of the project, then the releases and their plans, then ordinary work | "البحث الاول وبعدة مراجعة وبعدة اعادة هيكلة وبعدها الأصدارات" | `docs/RESTRUCTURING.md`, section 6, which states the sequence and why it is that one; `docs/AUTONOMY.md` §1 rows 12 and 10 carry the instruments it names |
| 40 | 26 Dec 2026 06:07 | The owner's name goes on the research, with his permission, and no agent's name does | "هو اسمي معروف وهتوقع بية ونا مديك الأذن" | Partly: `docs/research/paper.tex` (:19, "The owner only. No agent appears"). The authority to submit or publish, and where, is not recorded. See `CONFLICTS.md` C5 |

## How the work is run and reported

| # | date (EET) | decision | came from | where it lives |
| --- | --- | --- | --- | --- |
| 41 | 24 Dec 2026 05:20 | Messages keep coming while he is away, at intervals | "وبرضو يبققا ابعت رساسيل كل فترة" | Contradicted in part: `docs/AUTONOMY.md` (:493) says a daily "nothing happened" message is not sent. See `CONFLICTS.md` C2 |
| 42 | 24 Dec 2026 05:21 | He takes no decisions while he is away; the agent does | "مليش قرار انا مش موجود" | `docs/AUTONOMY.md` §2, the two tables |
| 43 | 26 Dec 2026 03:48 | The plan must survive his absence for a day or more, and be executable without him | "انا مش هبقا موجود ... ممكن مبقاش موجود يوم كامل فتخلص دة فعلا" | `docs/AUTONOMY.md` §2, §3 and §6; `docs/OWNER.md`, the batch of decisions waiting for him |
| 44 | 26 Dec 2026 03:52 | A review of the repository every 24 hours: new comments, discussions, stars, anything from outside | "وتراجع بستمرار كل 24 ساعة ... هل في حد بعت كومنت او في حاجا في المناقشة او في حد عمل نجمة" | `docs/AUTONOMY.md` §7, "The daily review" (:472-495) |
| 45 | 26 Dec 2026 04:17 | Unfinished things never stop, whatever happens | "افتكر تكون حاجا غير نهائية لا تتوقف ابدا مهما حصل" | `docs/AUTONOMY.md` §5, "Treating a ship as an ending", and §8 |
| 46 | 26 Dec 2026 05:28 | Research, releases and the decisions between them are the agent's to continue on its own | "اعتمد عليك تكمل ابحاث و تكمل الأصدارات وقراراتك بنفسك" | `docs/AUTONOMY.md` §2; `docs/OWNER.md`, "Not on this list, with the reason" (:162-176) |
| 47 | 26 Dec 2026 06:26 | The whole conversation is reviewed against the repository while he sleeps: what was decided and not written gets written, and what conflicts gets reported | "طب راجع المحادثة كلها ونا نايم" | This page and `CONFLICTS.md` |
| 48 | 26 Dec 2026 | The signature on a claim in the claims register may be given on his behalf by the director: `accepted_by` is signed as delegated, and this covers the register only - it does not cover publishing the paper, which still needs his own word. Row 49 closes the paper's publication question itself: it is not submitted anywhere and no venue is planned | "هو اسمي معروف وهتوقع بية ونا مديك الأذن" (26 Dec 2026 06:07:15 EET, 04:07:15Z). The sentence authorises signing claims in his name inside this repository and nothing more: it does not authorise submitting the paper, choosing a venue, or publishing anywhere outside the repository | `docs/CLAIMS.md`, "A delegated signature"; `CONTRIBUTING.md`, the merge rules |
| 49 | 26 Dec 2026 | The research paper is not submitted anywhere and no venue is planned: it is an internal design record. Releases are untouched - cutting a release here is not publishing outside the project | "فكك من ورقة البحث مش عاوزين ننشر حاجا هيا لينا احنا" - his Telegram message to the director at 19:29 EET, 26 December 2026, quoted verbatim with no punctuation added. Rendering, and not a quote: forget the research paper, we do not want to publish anything, it is ours. This closes the paper's publication question rather than answering it - no submission, no venue, no sign-off to give - and it does not touch `release-artifacts.yml`, which creates a release page with assets on a `v*` tag | `docs/CONFLICTS.md` C5 and D6; `docs/CLAIMS.md`, "A delegated signature"; `docs/RELEASE_BOUNDARY.md` row 7; `docs/README.md`, "The research record"; `docs/research/paper.tex` header |

## Corrections that are settled, and must stay settled

Each of these was wrong once, was corrected, and is recorded here so it is not
re-litigated. Every final position is already in a document that owns it.

| correction | final position | where it lives |
| --- | --- | --- |
| The greedy order's provenance | The order is reproducible from two commits: the table is in `docs/COVERAGE.md` at `0a46ada`, which touches only that file, and the script that produced it enters the repository at `1291ffb`, with `fn greedy` entering at `9ef8c7c`. It cannot be reproduced from `5474966`, which has neither. | `docs/COVERAGE.md`, "How to reproduce" (:168-180) |
| The bitfield marginal | `+576` is the marginal in both runs, and it lands on `6,390` of `9,325` on the current base. The `6,830` the pre-instrument run printed is withdrawn with the base it stood on. | `docs/ROADMAP.md` (:167-182); `docs/COVERAGE.md` (:258, :275-277); `docs/BITFIELD.md` (:38-50); `docs/SCOREBOARD.md` §2c |
| Where the two runs diverge | At their first step, `3,484` against `3,121`, not at the indirect step. | `docs/ROADMAP.md` (:175-176) |
| M3's premise | The earlier claim that including the callee would take the share from `1,291` to `3,484` is retracted in place, with the measurement that replaced it. | `docs/AUTONOMY.md` (:54-63) |
| M3b's pass number | Restated from `389` to `345` sole because the instrument changed, and the restatement is a dated decision rather than an edit in place. | `docs/ROADMAP.md` (:192-195); `docs/SCOREBOARD.md` §2c |
| The relocation record | `1,156` applied and `39` refused, not `1,179` applied; the correction is #98, and the page says so. | `docs/ROADMAP.md`, the M1 row (:218) |
| 50 | 31 Dec 2026 03:33 | A release ships the clean engine and the source, ready to work from, and nothing else: private and development files live in their own place so they never enter a release artifact | "عشان مينزلش في الأصدارات ... ياخد المحرك لوحدة نضيف و السورس كذالك ويكون جاهز للعمل علطول" | `.github/workflows/release-artifacts.yml` (`RUNTIME_FILES`, `CORE_SRC_DIRS`, `CORE_SRC_FILES`, `OPTIONAL_SRC_FILES` - the single source of truth for what a bundle carries); `.gitattributes` (`export-ignore`, for the archives GitHub builds on its own - **and it is the only thing keeping `AGENTS.md` and `CLAUDE.md` out, since both are tracked so a clone carries them**); `.gitignore` (tool state only, not documents); `CONTRIBUTING.md`, "What ships in a release" |
