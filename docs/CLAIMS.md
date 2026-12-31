# The claims register

Every number this project states in public - in a paper, an issue, a pull request body or
a release note - has a row here before it is used. One claim, one row: the figure, the
unit it is counted in, the source, the commit or locator it comes from, and the two names
that make it usable. The id is what prose cites, so a paragraph carries `C-05` and this
table carries the digits.

**A row is not usable until two fields are filled, in this order.** `reviewed_by` names
the agent that actually did the check - the reviewer, since it runs the command or reads
the source - and beside it the verdict reference: **the URL of the verdict comment on the
pull request, and the head SHA that comment names**, both. `accepted_by` names the author,
or the person the author delegated the signature to, with the date the number was accepted
for use.

**A delegated signature is marked as one, and cites the record of the delegation.** Where the
author has delegated the signature, the cell reads `Omar (delegated, docs/DECISIONS.md row 48,
26 Dec 2026)`: his name because he is the author, the row because that is where the delegation and
its scope are written, and the date it was given. The scope matters as much as the fact: row 48
covers the register and says in the same sentence that it does not cover publishing. A bare name is never a delegation, and no delegation covers publishing, because there is no publication to cover: the paper is an internal design record, it is not submitted anywhere and no venue is planned (`docs/DECISIONS.md` row 49). Releases are a separate thing and are unaffected. Each name sits on the
thing it did: the verifier verified, the author or the delegate took responsibility for the
number being in the paper. A row enters with both cells empty.

What counts as a verdict is not defined here: it is rules 1 to 3 of `CONTRIBUTING.md`'s
merge rules, and this register borrows them rather than restating them - a comment on the
pull request, posted before the merge, signed with the reviewer's role, naming a commit
and covering the whole pull request. A verdict that names an older head does not carry for
a newer one, so a row's reference has to name the head the row's source was read at.

There is no acceptance before a verdict, and no verdict without the check that produced
it. Neither cell records authorship: the author of the work is the owner, agents are
acknowledged as tools, and the paper is an internal design record: the owner decided on 26 December 2026 that it is not submitted anywhere and that no venue is planned, which closes the publication question this page used to leave open for the paper. Cutting a release in this repository is not publishing outside it.

**What is enforced, and what is not.** `scripts/check-claims.py` reads this file and, for
every row that cites a document in this repository, reads that document at the commit the
row names and fails when a number in the row does not appear in it. That is the check that
catches a right number attached to the wrong commit, which is the error this register has
made most often. The paper's build gate now exists: `make -f Makefile.paper claims` runs
`scripts/gen-claims-tex.py --strict`, which exits non-zero on any unsigned row, and
`.github/workflows/paper-claims.yml` runs that and `scripts/check-claims.py` on every pull
request and on `main`, and fails when the committed `docs/research/claims.tex` is not what the
register generates.

**One thing is not in the table header: a column inside `expect`.** A row may write
`"row label>>column header"` instead of a bare label, and the checker then requires the
figure's tokens to sit inside that column's cell of the row carrying the label, not anywhere
on the row. This exists because `docs/BENCHMARKS.md` carries the same path under several
releases: `24.47x` and `34.12x` share a row there, and without the column the check cannot
tell one from the other. The named column must be a header of the table the label's row sits
in, matched as a case-insensitive substring of that header cell; when the column is not in
that table, when the row is not in a table at all, or when the label itself is missing, the
check fails and its message names the column it looked for. Without `>>` the check is what it
was: the tokens in order on the label's line, or on the line after it when neither line is a
table row.

**An empty cell means the number is a draft**, whatever its source, and anything quoting
it says so. Where a row has been signed, both references have to be checkable: a head SHA
or a date, not a name on its own.

**A row marked `locator pending` cannot be cited at all.** The id exists so that the
paper's prose and this file agree from the start, and so that the gap is visible rather
than discovered later. A number whose source is not recorded here is not used in a

**A locator is not a lead.** A DOI, URL or title seen in a search result is a lead until
an index resolves it: two different DOIs surfaced for `C-24`, one of which resolves in
DBLP and Semantic Scholar and one of which does not resolve at all. A row records the
locator that was opened, and what part of the document was read.

**What this file is not.** It holds no method and owns no number. Every row cites a
document or a publication; where the source is a document in this repository, that
document remains the record and the row points at it with the commit it was read at.
Nothing here is added to `docs/COVERAGE.md` or `scripts/corpus.lock`.

**The id space.** `C-01` upward are this project's own figures and move when the corpus
moves. `C-20` to `C-34` are external or survey claims and never renumber, so a sentence
in the paper that cites Brossard keeps its id when our census is re-run.

| id | claim | figure | unit | source | section | expect | carries_at | measured_at | reviewed_by | accepted_by |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| C-01 | functions lowered whole, five-library corpus, unit as `docs/COVERAGE.md` states it | 1,292 of 9,325 (13.9%) | function | `docs/COVERAGE.md` | "Result, measured 2026-12-26" | "total" | `2a7d8c7` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/107#issuecomment-8083390273, head `2a7d8c7` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-02 | instructions inside a lowered function | 9,444 of 514,929 (1.8%) | instruction | `docs/COVERAGE.md` | "Result, measured 2026-12-26" | "9,444" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-03 | decoder coverage, distinct instruction words | 93,852 of 100,788 | distinct instruction word | `docs/COVERAGE.md` | "Result, measured 2026-12-26" | "Distinct words" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-04 | decoder coverage, weighted by how often each word occurs | 493,984 of 514,929 (95.9%) | instruction occurrence | `docs/COVERAGE.md` | "Result, measured 2026-12-26" | "493,984" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |

`C-03` carries no share: `docs/COVERAGE.md` prints the fraction and not a percentage, so
none is printed here either.

## The cause census, one row per cause

`docs/COVERAGE.md`, section "What to build next, ranked by functions unlocked", read at
`2a7d8c7`, the commit whose copy of the file carries these counts. The census does not
exist at `247ec72`, which holds 1,291 and no cause table; the numbers were measured at
`247ec72` with the harness brought in from #100, and `measured_at` says so. Unit is a
function in the five-library corpus.

| id | cause | sole | affected | source | section | expect | carries_at | measured_at | reviewed_by | accepted_by |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| C-05 | direct call (`BL`) to a target with no body in the unit | 1,829 | 5,022 | `docs/COVERAGE.md` | "What to build next" | "direct call" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-06 | direct branch (`B`/`B.cond`/`CBZ`/`TBZ`) outside the unit | 1,216 | 2,537 | `docs/COVERAGE.md` | "What to build next" | "direct branch" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-07 | decoder refuses: data processing immediate / bitfield | 345 | 952 | `docs/COVERAGE.md` | "What to build next" | "bitfield" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-08 | indirect branch or call (`BR`/`BLR`) | 281 | 992 | `docs/COVERAGE.md` | "What to build next" | "indirect branch" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-09 | decoder refuses: data processing register / conditional select or compare | 201 | 655 | `docs/COVERAGE.md` | "What to build next" | "conditional select" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-10 | system call (`SVC`) | 168 | 495 | `docs/COVERAGE.md` | "What to build next" | "system call" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-11 | decoder refuses: loads and stores / pair | 129 | 335 | `docs/COVERAGE.md` | "What to build next" | "pair" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-12 | decoder refuses: SIMD and floating point / data processing | 89 | 380 | `docs/COVERAGE.md` | "What to build next" | "SIMD" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-13 | decoder refuses: loads and stores / register, unscaled, pre/post-indexed or unprivileged | 83 | 447 | `docs/COVERAGE.md` | "What to build next" | "unscaled" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-14 | decoder refuses: data processing register / logical, shifted register | 82 | 196 | `docs/COVERAGE.md` | "What to build next" | "logical" | `bc101f8` | `247ec72` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |

**The greedy order uses nine of these ten**, and that is a fact about the ordering rather
than the register's boundary: C-05, C-06, C-08, C-07, C-09, C-10, C-12, C-13, and C-11 at
step 9. `C-14` is the row the order does not use. The greedy table's own tenth step is
logical immediate, which is **not a census row at all** and must not be labelled as one:
a paper that prints the greedy table says which census rows it ordered and names that
extra step for what it is.

*Sole* means the cause is the only thing blocking that function, so fixing it lowers the
function immediately. *Affected* means the cause appears somewhere in the function's set
and may sit behind other blockers. Neither is a correctness claim: a function counted as
lowered is one whose every instruction the translator accepted, not one that runs.

## The two-distribution census

`docs/COVERAGE.md`, section "Two distributions, measured 2026-12-26 at `4582b14`", read at
`629d664`, the head whose verdict signed it. The figures were produced at `4582b14` by the
reduce-then-merge path merged in #122 and are carried in the document at `629d664`; `measured_at`
records the run's commit and `carries_at` the commit where the number and its verdict meet, which
is the rule for every row in this file. The two blocks are never pooled and are not comparable
with each other, which is stated in the document and not restated per row.

| id | claim | figure | unit | source | section | expect | carries_at | measured_at | reviewed_by | accepted_by |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| C-38 | Debian trixie: functions lowered end to end, twenty-library block | 21,142 of 230,306 (9.18%) | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "21,142 of 230,306 functions lower" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-39 | Debian trixie: instruction occurrences inside the lowered functions | 133,515 of 28,612,770 (0.5%) | instruction occurrence | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "Instruction occurrences inside the lowered functions: 133,515" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-40 | Debian trixie: the translator accepts the encoding, weighted by occurrence | 26,619,367 of 28,612,770 (93.0%) | instruction occurrence | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "The translator accepts the encoding of 26,619,367" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-41 | Debian trixie, greedy step 1: direct call (BL) to a target with no body in the unit | +40,905 base after 62,047 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "direct call" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-42 | Debian trixie, greedy step 2: direct branch (B/B.cond/CBZ/TBZ) outside the unit | +34,991 base after 97,038 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "direct branch" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-43 | Debian trixie, greedy step 3: decoder refuses: loads and stores / register, unsigned immediate | +16,081 base after 113,119 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "register, unsigned immediate" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-44 | Debian trixie, greedy step 4: indirect branch or call (BR/BLR) | +17,066 base after 130,185 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "indirect branch or call" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-45 | Debian trixie, greedy step 5: decoder refuses: loads and stores / pair | +14,697 base after 144,882 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "pair" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-46 | Debian trixie, greedy step 6: decoder refuses: loads and stores / register, unscaled, pre/post-indexed or unprivileged | +14,237 base after 159,119 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "register, unscaled, pre/post" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-47 | Debian trixie, greedy step 7: decoder refuses: data processing immediate / bitfield | +11,813 base after 170,932 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "bitfield" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-48 | Debian trixie, greedy step 8: decoder refuses: loads and stores / literal | +11,639 base after 182,571 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "literal" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-49 | Debian trixie, greedy step 9: decoder refuses: data processing register / add/subtract, shifted register | +11,900 base after 194,471 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "add/subtract, shifted regist" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-50 | Debian trixie, greedy step 10: decoder refuses: SIMD and floating point / data processing | +8,665 base after 203,136 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "data processing" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-51 | Debian trixie, greedy step 11: decoder refuses: data processing register / conditional select or compare | +8,156 base after 211,292 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "conditional select or compar" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-52 | Debian trixie, greedy step 12: decoder refuses: data processing immediate / logical immediate | +4,245 base after 215,537 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "logical immediate" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-53 | Debian trixie: peak resident set of the largest single-library reduction | 1,516 MiB | MiB | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "Largest peaks" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-54 | Ubuntu noble: functions lowered end to end, twenty-library block | 225,416 of 1,215,562 (18.54%) | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "225,416 of 1,215,562 functions lower" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-55 | Ubuntu noble: instruction occurrences inside the lowered functions | 2,312,826 of 87,485,423 (2.6%) | instruction occurrence | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "Instruction occurrences inside the lowered functions: 2,312,826" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-56 | Ubuntu noble: the translator accepts the encoding, weighted by occurrence | 83,605,548 of 87,485,423 (95.6%) | instruction occurrence | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "The translator accepts the encoding of 83,605,548" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-57 | Ubuntu noble, greedy step 1: direct call (BL) to a target with no body in the unit | +590,878 base after 816,294 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "direct call" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-58 | Ubuntu noble, greedy step 2: decoder refuses: loads and stores / register, unsigned immediate | +61,018 base after 877,312 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "register, unsigned immediate" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-59 | Ubuntu noble, greedy step 3: indirect branch or call (BR/BLR) | +50,238 base after 927,550 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "indirect branch or call" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-60 | Ubuntu noble, greedy step 4: direct branch (B/B.cond/CBZ/TBZ) outside the unit | +44,936 base after 972,486 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "direct branch" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-61 | Ubuntu noble, greedy step 5: decoder refuses: data processing immediate / bitfield | +42,813 base after 1,015,299 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "bitfield" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-62 | Ubuntu noble, greedy step 6: decoder refuses: SIMD and floating point / data processing | +33,787 base after 1,049,086 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "data processing" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-63 | Ubuntu noble, greedy step 7: decoder refuses: loads and stores / pair | +30,843 base after 1,079,929 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "pair" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-64 | Ubuntu noble, greedy step 8: decoder refuses: loads and stores / literal | +17,517 base after 1,097,446 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "literal" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-65 | Ubuntu noble, greedy step 9: decoder refuses: loads and stores / register, unscaled, pre/post-indexed or unprivileged | +13,606 base after 1,111,052 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "register, unscaled, pre/post" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-66 | Ubuntu noble, greedy step 10: decoder refuses: data processing register / add/subtract, shifted register | +13,738 base after 1,124,790 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "add/subtract, shifted regist" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-67 | Ubuntu noble, greedy step 11: decoder refuses: data processing register / conditional select or compare | +14,741 base after 1,139,531 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "conditional select or compar" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-68 | Ubuntu noble, greedy step 12: decoder refuses: data processing immediate / logical immediate | +10,670 base after 1,150,201 | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "logical immediate" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-69 | Ubuntu noble: peak resident set of the largest single-library reduction | 1,395 MiB | MiB | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "Largest peaks" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-70 | Ubuntu noble without libdeal.ii: the same block with that library removed, its own denominator | 38,520 of 276,365 (13.94%) | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "Without it the same block is" | `629d664` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/136#issuecomment-8085229808, head `629d664` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-71 | Ubuntu noble block: functions the census attributes, split into those carrying at least one structural cause and those blocked only by instruction causes (a labelled view of the same block, not a second corpus) | 227,799 attributed, 155,273 carry a structural cause, 51,384 are blocked only by instruction causes | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "Counted that way, of the 227,799" | `af8eabf` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/140#issuecomment-8085579892, head `af8eabf` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-72 | Ubuntu noble block: how concentrated it is in one library - the library's share of the block's functions and of its lowered functions (a labelled view of the same block, not a second corpus) | libdeal.ii holds 939,197 of 1,215,562 functions and 186,896 of 225,416 lowered | function | `docs/COVERAGE.md` | "Two distributions, measured 2026-12-26" | "holds 939,197 of the 1,215,562 functions" | `af8eabf` | `4582b14` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/140#issuecomment-8085579892, head `af8eabf` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-73 | the class-agnostic refusal census over the pinned busybox image, after the scalar double arithmetic lowering | 533 of 356,715 executable words (0.15%); class 243 (scalar double precision) 63 of 160. Earlier: 567 and 97 after the arithmetic lowering, 600 and 130 before it | executable word | busybox-arm64 sha256 `61781806ad3650b0b9d2b3fc6971e2bffdca967af1a95375abd0578bafff14fb`, measured by `cargo run -p translation-core --release --example refused_words -- <image>`; the class figure is the `by class` table's top-11-bits row 243 | `refused_words` output, line `REFUSED` and the class table | "REFUSED 533 of 356715" | `1103683` | `1103683` | | |


## Figures the documents state in other units

These are the numbers the rest of the repository quotes, kept here so that no public
number lives outside the register. Each keeps the unit it is counted in.

| id | claim | figure | unit | source | section | expect | carries_at | measured_at | reviewed_by | accepted_by |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| C-15 | the roadmap's floor that shipping already guarantees | 5,008 of 9,325 (53.7%) | function | `docs/ROADMAP.md` | "The floor that shipping already guarantees" | "5,008" | `66206c1` | not recorded | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/101#issuecomment-8082995661, head `66206c1` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-16 | M3's floor, fixed before the work | 4,663 of 9,325 (50.0%) | function | `docs/AUTONOMY.md` | "What exists today, and the thing that is wrong with it" | "4,663" | `bc101f8` | not recorded | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/100#issuecomment-8082722865, head `bc101f8` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-17 | the project's current translation speed: translator divided by the native C reference in the same run | 13.29x, the lowest of the three columns | ratio to native | `docs/BENCHMARKS.md` | "" | "Translator ÷ native C, same run>>v1.0.0" | `37cfa92` | `876bafd` on `ubuntu-latest` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/103#issuecomment-8083310669, head `37cfa92` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-18 | the interpreter divided by the same native C reference, same run and same table | 24.47x | ratio to native | `docs/BENCHMARKS.md` | "" | "Interpreter ÷ native C, same run>>v1.0.0" | `37cfa92` | `876bafd` on `ubuntu-latest` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/103#issuecomment-8083310669, head `37cfa92` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-19 | relocations applied in the corpus, and refused | 1,156 applied, 39 refused, 1,195 fixups | relocation | `docs/RELOCATIONS.md` | "" | "1,156" | `2136034` | `59ac43d` | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/98#issuecomment-8081864510, head `2136034` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |

`C-19` is counted in relocations, not functions, and the 39 refusals are the same unit:
14 `TLS_TPREL64`, 2 `IRELATIVE` and 23 against symbols imported from `ld.so`. Mixing them
into a function count is the error this row exists to prevent.

## External claims

Ids here are fixed: they are what the related-work section cites, and they do not move
when our corpus does.

| id | claim | figure | unit | source and locator | commit | reviewed_by | accepted_by |
| --- | --- | --- | --- | --- | --- | --- | --- |
| C-20 | Brossard's corpus and pipeline-completion evaluation | 39,364 binaries, eleven distribution releases, five architectures, four translators | binary | Brossard, *Binary Translation for Multi-Architecture Security Analysis*, C&ESAR'26, §3.3 and Table 1. `https://2026.cesar-conference.org/program-media/CESAR-2026_paper-2894.pdf`, retrieved 2026-12-26 | none: a paper, so a locator and retrieval date stand in its place | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-21 | RetDec completion on ARM64, and Anvill on the same set | 79.1% and 15.2% of 8,933 | binary | same paper, Table 1, ARM64 row | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-22 | Anvill on RISC-V, RetDec on RISC-V, and both tools on PowerPC64 | 94.1% and 12.3% of 4,952 RISC-V binaries; 0.0% of 8,134 PowerPC64 binaries | binary | same paper, Table 1 | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-23 | executed translations that matched their original | 58 of 60 | binary | same paper, §3.5, UQBT validation | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-24 | learned translation rules | no figure registered | - | Wang et al., *Enhancing Cross-ISA DBT Through Automatically Learned Translation Rules*, ASPLOS 2018, DOI `10.1145/3173162.3177160`, DBLP `conf/asplos/WangMZY18`. Index record only | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-25 | parameterised translation rules | no figure registered | - | Jiang et al., *More with Less: Deriving More Translation Rules with Less Training Data for DBTs Using Parameterization*, MICRO-53 2020, DOI `10.1109/MICRO50266.2020.00043`, `microarch.org/micro53/papers/738300a415.pdf`. Title page and front matter, retrieved 2026-12-26 | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-26 | learned rules raise dynamic and static coverage, and the speedup they buy | dynamic 55.7% to 69.1%, static 52.2% to 61.8% on SPEC CINT2006; up to 1.65x and 1.19x average speedup | percent of instructions; speedup ratio | Song et al., *Unleashing the Power of Learning: An Enhanced Learning-Based Approach for Dynamic Binary Translation*, USENIX ATC 2019, `usenix.org/system/files/atc19-song_0.pdf`, presentation page `usenix.org/conference/atc19/presentation/song`. Abstract, retrieved 2026-12-26. The earlier characterisation of this work as stating coverage is a fundamental limitation came from the authors' slides, not the paper, and is withdrawn | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-27 | Digitalis lite tier instruction coverage | about 98% | instruction | Digitalis, `CLAUDE.md` at `github.com/DigitalisX64/digitalis`, branch `android-latest-release`, commit `91ce858703d28950dfe494eb18b6a2058dcd6569`. Repository file read, 2026-12-26. It is a file at a commit, not a claim in a README | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-28 | SoK on binary lifters, failure statistics per tool | no figure registered | tool | *SoK: Demystifying Binary Lifters Through the Lens of Downstream Applications*, IEEE S&P 2022, DOI `10.1109/SP46214.2022.9833799`. Index record plus an excerpt naming Table V; **the table itself was not read**, and nothing from it is quoted until it is | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-29 | EFACT mangled-EXF recovery against RetDec and McSema, and the benchmark gain with McSema | 96.4% and 97.3% better recovery; with McSema, 36.7% more benchmarks correct x86-64 to x86-64 and 93.6% more x86-64 to AArch64 on EEMBC | function declaration; benchmark | *EFACT: an External Function Auto-Completion Tool to Strengthen Static Binary Lifting*, Journal of Systems and Software 215, article 112092, 2024, DBLP `journals/jss/ZhangLWHG24`. The published abstract, not the arXiv version. The ACM landing page shows a 2026 date while the volume and Semantic Scholar give 2024; the row records 2024 and notes the page | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-30 | enclave binary compatibility syscall coverage | large majority, not all | syscall | Cui, Shinde, Sen, Saxena, *Dynamic Binary Translation for SGX Enclaves*, `arXiv:2103.15289`. Sentence verified in the full text, 2026-12-26 | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-31 | an instruction-level blocker from real code in the sibling ISA: one-register list for the `POP`/`LDMIA` Thumb32 instruction | no figure registered | instruction | QEMU work item 1799, `gitlab.com/qemu-project/qemu/-/work_items/1799`. Page read, 2026-12-26. **AArch32, not AArch64** - 32-bit Arm code on 64-bit Arm platforms, cited as the same phenomenon in the sibling ISA and never as an ARM64 example | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-32 | prebuilt APKs through one translator's gate | 135 pass, 2 fail, of 137 | application | Digitalis, `docs/RELEASE_NOTES.md`, entry dated 2026-09-13, commit `91ce858703d28950dfe494eb18b6a2058dcd6569`. File read, 2026-12-26 | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-33 | per-title performance on one board, posted by a user | no figure registered | title, performance | ptitSeb/box64 issue 3593, "Bunch of game performance tested on rk3588", `github.com/ptitSeb/box64/issues/3593`. Page read, 2026-12-26. It is a performance table, **not a compatibility list**, and is not cited as one | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-35 | a taxonomy of errors in C decompilers | no figure registered | a discrepancy at an intermediate program state, per program | Sirlanci, Yagemann, Lin, *An Empirical Study of C Decompilers: Performance Metrics and Error Taxonomy*, ASIA CCS 2025, DOI `10.1145/3708821.3733877`. It classifies why decompiled output is **wrong**; this paper classifies why a translation is **refused**, and its subject is decompilers | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-36 | a taxonomy of reassembly errors, with a detection tool and a benchmark | no figure registered | a reassembly error instance in the rewritten binary | Kim, Kim, Lee, Jee, Cha, *Reassembly is Hard: A Reflection on Challenges and Strategies*, USENIX Security 2023. Taxonomy plus a detector; not a per-cause census over shipped libraries | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-37 | a comparative evaluation of x86-64 binary rewriters | no figure registered | binary times tool, with rewrite success as the outcome | Schulte, Brown, Folts, *A Broad Comparative Evaluation of x86-64 Binary Rewriters*, CSET 2022, DOI `10.1145/3546096.3546112`. It predicts success from features of the binary; it does not attribute a failure to a cause inside the binary | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |
| C-34 | the absence claim itself: no prior work attributes each blocked unit to its **sole** blocking cause and ranks causes by how many units fixing each would unlock, over shipped libraries, at function granularity, on a pre-registered corpus | no figure | - | scope: binary translation, binary lifting, emulation and dynamic compilation literature, plus error taxonomies for decompilers (C-35), reassembly (C-36) and binary rewriters (C-37), and the reference lists of C-20 to C-29, through December 2026. Search strings to be recorded on this row before it is cited | none | quality reviewer (Barzek) - https://github.com/omarabdhkem/Barzek/pull/108#issuecomment-8083970975, head `066debc` | Omar (delegated, `docs/DECISIONS.md` row 48, 26 Dec 2026) |

**C-20 to C-23 are read.** I fetched the paper and checked the ARM64 row of Table 1 and
the UQBT validation paragraph. Two facts about C-20 and C-21 belong beside them wherever
they are cited: the unit is a whole binary, accepted when it emits an x86-64 ELF that
parses, has a `.text` section, carries `e_machine = EM_X86_64` and links, which the paper
states is necessary but not sufficient for correctness; and the population is eleven
distribution releases, against this project's five libraries and the twenty per
distribution its corpus is being built to. So 79.1% must never be printed as a
function-level figure.

**C-24 to C-33 now carry locators, and three of them carry a warning.** `C-28`'s table
was not read, so nothing from it is quoted. `C-31` is AArch32 and is cited only as the
sibling ISA. `C-33` is a performance table, not a compatibility list. A row with a warning
is citable for what the warning permits and for nothing else.

## Adding a row

A row is added in the pull request that first uses the figure, not after. It carries the
figure as the source states it, the unit, the source, the commit or locator, and both
name cells empty. If a figure cannot be written without changing `docs/COVERAGE.md` or
`scripts/corpus.lock`, it is not added here; it waits until the change that owns it lands.

Three cells steer the check, and each fails in its own way:

| cell | what it requires | when it fails |
| --- | --- | --- |
| `section` | a heading in the cited document whose text contains this value, matched case-insensitively; the figure is then looked for inside that section only. **An empty cell means the whole document** | the heading is not in the document at that commit |
| `expect` | a literal that appears on the line carrying the figure; the figure's numbers must then appear in order on that line, or on the line after it when neither line is a table row, which is how a wrapped prose figure passes | the literal is on no line, or the numbers are not on it in order, or the only place they appear is the next table row |
| `expect>>column` | the same literal, with the numbers confined to the cell under the named column of the row carrying it. The column must be a header of that row's table, matched against the whole header cell and not as a substring, ignoring case and surrounding backticks. There is no line-after allowance here: a table row is one line, so a figure that does not fit its cell is not in it | the column is not a header of that table, the literal's line is not in a table, the label is on no line, or the cell does not carry the numbers |

`>>` exists because one row can carry the same figure under several releases, and without
the column a number lifted from the neighbouring column passes. `expect` and
`expect>>column` are one cell: write one or the other, never both. A cell that ends in `>>`
with no column after it fails rather than checking nothing, because a row that claims a
column and checks none is worse than a row that claims none.
