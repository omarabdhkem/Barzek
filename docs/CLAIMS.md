# The claims register

Every number this project states in public - in a paper, an issue, a pull request body or
a release note - has a row here before it is used. One claim, one row: the figure, the
source it comes from, the commit that source was measured at, and who has checked it.

**A row is not usable until `reviewed_by` carries a verdict.** An agent may write a row,
and may run the measurement a row records; an agent may not sign one. Signing works like
this: a row enters with the cell empty, the reviewer posts a verdict on that number, and
then the director of the project - not the author of the row and not its measurer -
fills the cell with their identity and the verdict reference, the reviewer's head or the
date the verdict was posted. Never before the verdict, and never for a number the
reviewer has not checked. The cell records technical review, not authorship: the author
of the work is Omar, agents are acknowledged as tools, and the paper is not published
without his sign-off.

**What this file is not.** It holds no method and owns no number. Every row cites a
document or a publication as its source; where the source is a document in this
repository, that document remains the record and the row is a pointer to it with the
commit it was read at. Nothing here is added to `docs/COVERAGE.md` or
`scripts/corpus.lock`, and this file changes neither.

## The rows

| # | claim | figure | source | commit | reviewed_by |
| --- | --- | --- | --- | --- | --- |
| 1 | Functions lowered whole, five-library corpus, unit as `docs/COVERAGE.md` states it | 1,292 of 9,325 (13.9%) | `docs/COVERAGE.md`, "Result, measured 2026-12-26 at `247ec72`" | `247ec72` | |
| 2 | Instructions sitting inside a lowered function | 9,444 of 514,929 (1.8%) | `docs/COVERAGE.md`, same section | `247ec72` | |
| 3 | Decoder coverage, distinct instruction words | 93,852 of 100,788 | `docs/COVERAGE.md`, same section | `247ec72` | |
| 4 | Decoder coverage, weighted by how often each word occurs | 493,984 of 514,929 (95.9%) | `docs/COVERAGE.md`, same section | `247ec72` | |
| 5 | The cause census: functions blocked by each cause, sole and affected | the eight rows below | `docs/COVERAGE.md`, "What to build next, ranked by functions unlocked" | `247ec72` | |
| 6 | RetDec translation completion on ARM64, as published | 79.1% of 8,933 ARM64 binaries | Brossard, *Binary Translation for Multi-Architecture Security Analysis: A Large-Scale Empirical Evaluation of Translation Pipeline Completion*, C&ESAR'26, Table 1 (full-dataset completion rates, 39,364 binaries), ARM64 row. `https://2026.cesar-conference.org/program-media/CESAR-2026_paper-2894.pdf`, retrieved 2026-12-26 | no commit - a published paper; the locator and the retrieval date stand in its place | |

**Row 3 carries no share.** `docs/COVERAGE.md` prints the fraction and not a percentage,
so none is printed here either; a share computed here would be a second number with no
row of its own.

**Row 6 is a claim about someone else's result, and it is here for one reason:** the
paper compares its 13.9% against RetDec's 79.1%, and an external figure that is read
wrongly is worse than no comparison. Two facts about it belong beside the row. Its unit
is a whole binary, not a function: RetDec is counted as complete when it emits an x86-64
ELF that parses, has a `.text` section, carries the right `e_machine` and links, which the
paper states is necessary but not sufficient for the output to be correct. And its
population is 8,933 ARM64 binaries drawn from eleven distribution releases, against this
project's current five libraries and the twenty per distribution the paper's corpus is
being built to. The comparison in the paper must say both, and must not present
79.1% as a function-level figure.

## Claim 5 in full

The census as `docs/COVERAGE.md` prints it at `247ec72`, all ten cause rows:

| sole | affected | cause |
| --- | --- | --- |
| 1,829 | 5,022 | direct call (`BL`) to a target with no body in the unit |
| 1,216 | 2,537 | direct branch (`B`/`B.cond`/`CBZ`/`TBZ`) outside the unit |
| 345 | 952 | decoder refuses: data processing immediate / bitfield |
| 281 | 992 | indirect branch or call (`BR`/`BLR`) |
| 201 | 655 | decoder refuses: data processing register / conditional select or compare |
| 168 | 495 | system call (`SVC`) |
| 129 | 335 | decoder refuses: loads and stores / pair |
| 89 | 380 | decoder refuses: SIMD and floating point / data processing |
| 83 | 447 | decoder refuses: loads and stores / register, unscaled, pre/post-indexed or unprivileged |
| 82 | 196 | decoder refuses: data processing register / logical, shifted register |

**The greedy order uses eight of these ten**, and that is a fact about the ordering, not
the register's boundary. In order, they are: direct call to a target with no body; direct
branch outside the unit; indirect branch or call; data processing immediate / bitfield;
data processing register / conditional select or compare; system call; SIMD and floating
point; loads and stores / register, unscaled. The two rows the order does not use are
loads and stores / pair, and data processing register / logical shifted. A paper that
prints the greedy table says which eight it ordered; a paper that prints the census
prints all ten.

*Sole* means the cause is the only thing blocking that function, so fixing it lowers the
function immediately. *Affected* means the cause appears somewhere in the function's set
and may sit behind other blockers. Neither is a correctness claim: a function counted as
lowered is one whose every instruction the translator accepted, not one that runs.

## Adding a row

A row is added in the pull request that first uses the figure, not after. It carries the
figure as the source states it, the source, the commit or the locator, and an empty
`reviewed_by`. If a figure cannot be written without changing `docs/COVERAGE.md` or
`scripts/corpus.lock`, it is not added here; it waits until the change that owns it lands.
