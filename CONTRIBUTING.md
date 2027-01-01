# Contributing to Barzek

Thanks for helping. This project is an alpha proof of concept: it translates
a deliberately small ARM64 subset, and the most valuable contributions are
usually tests, honest documentation, and explicit errors, not more surface
area.

Please read [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) first. Report security
issues through [`SECURITY.md`](SECURITY.md), never in a public issue.

## Development setup

Requirements:

- Rust 1.90 or newer (edition 2024).
- A C compiler (`cc`) for the C11 ABI shim in `crates/proxy-bridge`.
- A Unix-like host (Linux or Android); `mmap`/`mprotect` are used.

Use the devcontainer (`.devcontainer/devcontainer.json`) if you want the Rust,
Java, and Android NDK toolchains in one image. Android cross-builds are
optional: `make cross-compile` skips them when the NDK is missing.

```sh
cargo build --workspace
cargo test --workspace
```

The command-line tool is the quickest way to see the engine do something. It
writes its own fixture object, then calls one function of it:

```sh
cargo run -q -p barzek-cli --bin barzek-run -- --emit-fixture /tmp/libbarzek_images.so
cargo run -q -p barzek-cli --bin barzek-run -- /tmp/libbarzek_images.so add 20 22
```

Two libraries at once, each reading its own constant:

```sh
cargo run -q -p barzek-cli --bin barzek-run -- --emit-pair /tmp/barzek-pair
cargo run -q -p barzek-cli --bin barzek-run -- --pair /tmp/barzek-pair/a.so /tmp/barzek-pair/b.so
```

`42` is a visibility check rather than a correctness proof - the translated code
still embeds the address it was compiled at - but if it prints something else,
the loader, the map, the translator or the calling convention has changed.

### Commit identity

Every commit that lands here is authored by the owner. Set the identity in every
sandbox that commits to this repository:

```sh
git config user.name "Omar"
git config user.email "146740407+omarabdhkem@users.noreply.github.com"
```

The address must be the **numeric** noreply form of one of the owner's two GitHub
accounts: `146740407+omarabdhkem@users.noreply.github.com` for the account this
repository is under, or `322923030+m7xdev@users.noreply.github.com` for the second
one, which is the credential that pushes here. The display name may vary -
`m7x_dev`, `Omar` and `omarabdhkem` all appear in the history - but the numeric id
is what GitHub attributes a commit by, and a login can resolve to somebody else's
account where an id cannot.

A wrong author email credits the work to a stranger's profile:
`omar@users.noreply.github.com` belongs to a different GitHub account (id 196368,
"Omar Khudeira"), and nine commits from 28 December 2026 are credited to it on the
contributors page. Those commits are the owner's own work, pushed under his
credentials; only the author field was wrong.

**What enforces it.** `scripts/check-commit-identity.py`, run by `scripts/check.sh`
on every pull request. It reads the author field of every commit in the merge-base
range against the branch being pushed to and fails on an address that is neither of
the two numeric forms above. A bot's own `[bot]@users.noreply.github.com` address
is accepted, because a bot cannot author as the owner and its own address is the
correct attribution for its work. The check **refuses to pass** on a shallow clone
or when it cannot resolve the range, rather than skipping: a check that cannot see
the history has not checked anything.

This requirement stood as prose until 31 December 2026, and the history says what
prose bought: at `6dc2ae1`, 871 of main's 1,302 commits carry the primary numeric
address and 13 the m7xdev one; 45 carry the plain
`omarabdhkem@users.noreply.github.com` form, and 45 of the last 60 carry something
else - `omar@example.com`, `agent@instinct.com`, `engine@barzek.local`,
`maabar@example.invalid`, or the plain form. The nine from 28 December are the only
ones that reached a stranger, because the other addresses are placeholders GitHub
cannot attribute to an account at all; a placeholder is still a wrong author field,
which is why the check refuses it rather than only refusing the one that did damage.
The plain form is refused by the check as well, since it names the account rather
than its id. Those commits are history and stay as they are: the check reads what is
pushed from now on.

## The validation gate

Every change must pass all four commands from the workspace root before it is
reviewed:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench --no-run
```

CI runs the same gate on every pull request, plus a debug and a release build.
If a command cannot run in your environment, say which one and what you ran
instead in the pull request description. Do not mark a box you did not run.

Run the gate on the commit you are merging, not on an earlier one. A green CI
run does not replace reading the diff.

A passing run is only evidence if the test could have failed. An equality
assertion over zero-filled data passes even when the path skips its work, so a
test that guards behaviour needs deterministic non-zero input, an assertion
that the reference result is non-zero, and equality against an independently
computed value.

Benchmark numbers come from a real run in the same environment, with the
machine and toolchain recorded beside them. Never a number produced by
reasoning.

Note: CI pins clippy to the stable toolchain it runs, so a newer local toolchain may report lints the gate does not.


### Numbers state what they count

Every number this project reports states, in the same line where it is printed,
what it counts, what it excludes, and its denominator. A metric that cannot be
stated that way is not ready to be quoted. Three numbers have already misled
readers here because the name did not match what was measured: a coverage
percentage quoted over two different denominators, a gate check using
`grep -v ' 0 failed'` that exits 1 when everything passes and so failed open,
and a `checked` count that counted fixture words rather than verified encodings,
so a skipped comment could inflate it. When a number hides a gap, prove the fix
by making the number move: break one case and show the count change.

**A number has one owner.** Every number the project quotes is owned by
[`docs/SCOREBOARD.md`](docs/SCOREBOARD.md): the value, the commit it was measured at,
and the tool or command that produced it. A document that needs a number references it
there, or prints it with its commit and its tool beside it so a reader can see whether
it is current. A number in two places, changed in one, is a wrong number in the other,
and the person who changes it cannot see the copies - which is how this repository
published 2,537 as the largest cause when 5,022 was, in two documents, and restated 389
to 345 in one place while four others kept the old value.

## Encoding fixtures

Fixture encodings are hand-typed, and a wrong constant is invisible to the test
suite: the interpreter and the translator both decode whatever constant they are
given, so they agree with each other and with the mistake. Every word in a
fixture body is checked against `llvm-mc` instead: it must disassemble to a real
instruction, that disassembly must assemble back to the same word, and the
fixture's comment must assemble to the same word.

Bit fields are decoded by a tool, never by eye. Read a ModRM byte through
`objdump -D -b binary -m i386:x86-64 -M intel` and an ARM word through
`llvm-mc -triple=aarch64 -show-encoding`, and trust the tool over a hand count
of bit positions.

The failure mode is not "someone made a mistake", it is that the test and the
code were derived from the same misreading, so the test cannot see the bug. It
has happened four times in this project: CTR_EL0's op1 split (table and fixture
both wrong), NZCV read from bits 3..0 instead of 31..28, ModRM reg versus r/m in
the CMOVcc encoder, and the CSINV/CSNEG op2 field with fixture words that were
wrong in the same direction, so a decoder bug and a fixture bug cancelled and
the suite went green on an instruction that did not exist.

Every encoder helper therefore gets at least one test that disassembles its own
output: an encoder that swaps two operand fields still emits valid bytes, and
only the disassembly shows it.


```sh
make fixtures-check
```

It needs `llvm-mc` on `PATH` (LLVM 15 or newer). CI runs it in the `Encoding
oracle` job (`.github/workflows/encodings.yml`), which installs and pins LLVM 18
on `ubuntu-24.04`, so a fixture change is checked whether or not you run it
locally. Running `make fixtures-check` yourself is still the faster loop.

The assembler and the disassembler disagree on some system register names:
`ctr_el0` assembles to the `S3_0` form while `CTR_EL0` assembles to `S3_3`,
and the disassembler reads `0xd53b0020` as `CTR_EL0`. One direction is not a
check. When they disagree, trust the disassembly and the architecture manual,
and make the fixture comment match the encoding you actually use.


## What belongs here

The workspace is limited to `crates/translation-core` and
`crates/proxy-bridge`. The plan is [`docs/ROADMAP.md`](docs/ROADMAP.md), which
records what shipped and what the next five milestones have to prove. Work
outside the current milestone should be discussed in an issue before it becomes
a pull request.

Out of scope until a milestone says otherwise, and [`docs/ROADMAP.md`](docs/ROADMAP.md)
is where a milestone says so: NEON/SVE, atomics, signals, JNI, ART integration,
namespace isolation, and any claim of production sandboxing. Three entries left
this list when v1.1 took them: relocations at M1, dependency resolution at M2, and
thread-local storage at M5. All three are in scope now, and the roadmap's table
says how far each has got.

Upstream projects (Berberis, Digitalis) are external references only. Do not
vendor, build, or link their code into this workspace.

## Rules for engine changes

These come from the v0.5 plan and apply to every change that touches
translation or execution. They hold in every repository we work on - this one,
Maabar, naqi, CarXpert, and every repository after them - and one rule outranks
the rest:

**A rule that is not enforced by a script in CI is not a rule.**

A rule that lives only in a README is a rule nobody follows, including whoever
wrote it. The proof is a few lines up this page: `docs/BETA-READINESS.md`
declared one run while three different commits sat in its body, and the thing
that held was `scripts/check-doc-attributions.py`, not the resolution. So a new
rule arrives with its check in `scripts/check.sh`, or it is written down as a
preference and labelled one.

Where the list below stands tonight, stated so nobody assumes a check that is
not there: rule 2 is the type (`is_supported` is exhaustive, so a new
instruction cannot fall through silently) and rule 3 is the test suite. Rule 5
is `scripts/check-claims.py` plus the docs index and attribution checks. Rule 7
is `set -euo pipefail` in the gate itself. **Rule 1 has no check** - nothing
refuses an instruction that reached the translator without a differential test -
and **rule 6 has no check either**: a forgotten cache bump passes every step.
Rules 1, 4 and 6 are review disciplines until someone writes the script, and
this paragraph is the list of what is owed.

1. **Interpreter first.** No instruction enters the translator without a
   differential test against the interpreter. If the interpreter does not
   implement it, implement it there first.
2. **Explicit failure.** An unsupported instruction is a `TranslationError`.
   Never a silent fallback, never a partial translation.
3. **Keep the invariants.** W^X executable memory, bounded execution steps,
   and guest memory that is virtual and never a host pointer.
4. **Contract notes.** If a change alters the ABI contract or its limits, add
   a line to `docs/NATIVE_BRIDGE_CONTRACT.md` in the same pull request.
5. **Claims follow code.** Every factual sentence added to `README.md`, `docs/`,
   or a doc comment is checked against code that actually exists. Models invent
   function names, allocation behaviour and call paths; this is the defect class
   that reaches `main` most often.
6. **Bump the cache version with the lowering.** `TRANSLATOR_CACHE_VERSION` in
   `crates/translation-core/src/translator.rs` is part of the persistent
   code-cache key. Any change to the emitted x86_64, or to the set of lowered
   instructions, bumps it in the same commit. If you forget, the tree is correct
   and the tests pass, but a block cached under the old lowering keeps answering
   with the old result, so the fix appears to do nothing. The symptom - "I fixed
   it and the number did not move" - is the cache, not the fix.
7. **A pipeline hides the failure.** `cargo test | tee log | grep ...` returns
   the exit status of `grep`, not of `cargo`, so a failing test can still be
   followed by a commit. Capture the test exit status explicitly, or run the
   pipeline under `set -o pipefail`.
8. **A diff-based check can pass on an empty diff.** Rule 6 is enforced by
   `scripts/check-cache-version.py`, which reads a diff, and a clone with no
   `origin/main` - or one whose base resolves to `HEAD` itself, which is what a
   local `main` pointing at your own branch looks like - gives it nothing to
   read. It refuses the first case and passes the second, so a green run from
   such a clone has not checked the cache version at all. Fetch the base, or
   pass `--base REF` naming the commit the work started from, before you read a
   PASS from any diff-based check. The same trap caught a real slice: the check
   was run, printed nothing to read, and the tree went out without the bump.
   The same shape costs a run before it reaches the gate: `cargo --version` in a
   non-interactive shell says `command not found` while a full toolchain sits in
   `~/.cargo/bin`, because that directory is on the path only for an interactive
   login. Put `export PATH="$HOME/.cargo/bin:$PATH"` at the top of any script or
   agent step that runs the gate, and read `command not found` as "not on the
   path" rather than "not installed" before concluding there is no toolchain.

## Versions, releases and commit messages

These are the rules the owner set for every repository, not only this one. Each is
listed with **what enforces it**, because a rule with no script behind it is a rule
nobody follows - and where nothing enforces it, that is stated rather than implied.

| Rule | Enforced by |
| --- | --- |
| **SemVer 2.0.0**: a break bumps MAJOR, backward-compatible functionality bumps MINOR, a fix bumps PATCH | `scripts/check-version.py` rule 5 checks the **step** between the newest two tags is one of the three. Whether a change *is* breaking is a judgement, and no script can make it - that part is prose |
| **The number only goes up**, in one of those three steps | `scripts/check-version.py` rule 5: a backwards or skipped step fails |
| **`v1.0.0` stays where it is.** It was declared early and moving down breaks every link | `scripts/check-version.py` rule 5, which refuses a step backwards |
| **Nothing above `0.x` before M7 closes**: a patch bump is fine, any minor or major move is a pre-release | **prose only.** A check needs M7's state, which lives in prose in the milestone documents. The shape it would take: refuse a non-pre-release minor or major bump while `docs/MILESTONE-7.md` carries no closed marker |
| **Pre-release order** `alpha` then `beta` then `rc` under the target number | **prose only** for the ordering. The checker accepts any label; semver's own precedence orders them, and the tag/version equality below is what stops a label being dropped by accident |
| **The tag and the file say the same thing**: tag `v1.2.3`, `Cargo.toml` `1.2.3`, labels included | `scripts/check-version.py` rule 4, which compares the whole string, and rules 2-3, which refuse a crate that stops inheriting the workspace version |
| **Every workspace crate takes the same version** | rules 2 and 3: the member must inherit, and `cargo metadata` must agree |
| **The bump and the tag land in the same commit** | **prose only.** Nothing in the tree can tell a missing tag from a tag that has not been pushed yet |
| **Conventional Commits**: `feat:`, `fix:`, `feat!:`, `docs:`, `style:`, `ci:`, `refactor:`, `test:` | **prose only, for now.** The check belongs in `scripts/check-version.py` beside the rules above - it already reads the manifest and the tags - and is not written yet |
| **No coverage or performance number without its population, its input set, its commit, and the distinction between Lowered, Entered & Returned and Matched qemu** | `scripts/check-claims.py` (every registered figure is in the document it cites, in the named section and column) plus the docs attribution check (a page that declares one run names no other commit as current) |

The rule that outranks the list: **a rule that is not enforced by a script in CI is
not a rule.** Where the table says "prose only", that is the debt, written down so it
can be paid rather than forgotten.

## Two ways a check can be a wall

**A required check must run for every pull request it gates, or it must not be
required.** `rust-ci.yml` triggers on `pull_request` with `branches: [main]`. A
pull request opened against a feature branch therefore never runs those jobs, and
when the base branch is later deleted and GitHub retargets the pull request to
`main`, **no event is created: a retarget is not a trigger.** The jobs sit at
"Expected - waiting for status to be reported" for ever, and the pull request
cannot merge. Close and reopen may not help either. What does work is a new head
commit: rebase onto `main` and push, which fires `synchronize` against the right
base. **So a stacked pull request should say in its description which checks have
not run and why**, or a reader will take a partial green for a complete one.

**Force-push a rebased feature branch; never `main`.** Rewriting a branch you
just rebased is the normal way to move it. The rule against force-pushing is
about `main` and about history other people depend on. Use
`--force-with-lease=refs/heads/<branch>:<expected-sha>`, **with the expected SHA
from a fresh `ls-remote` in the same run** - this repository is pushed by URL, so
there is no remote-tracking ref and the bare `--force-with-lease` rejects with
`stale info`. Without the fresh SHA it is a `--force` with extra typing.

## What ships in a release, and where a private file goes

A release artifact carries **the clean engine and the source, ready to work from,
and nothing else**. Two mechanisms enforce that, and they are the only two:

1. **The packaging workflow decides what a bundle contains.**
   `.github/workflows/release-artifacts.yml` names its contents in one place:
   `RUNTIME_FILES` (`LICENSE README.md SHA256SUMS.txt libproxy_bridge.so`),
   `CORE_SRC_DIRS` (`crates docs`), `CORE_SRC_FILES`
   (`Cargo.toml Cargo.lock Makefile README.md LICENSE`) and `OPTIONAL_SRC_FILES`
   (`CONTRIBUTING.md CODE_OF_CONDUCT.md SECURITY.md`). Packaging and verification
   both read those lists, so the two cannot drift.
2. **`.gitattributes` keeps developer and agent tooling out of the archives
   GitHub builds on its own** - `/.github`, `/.opencode`, `/.devcontainer`,
   `/AGENTS.md`, `/CLAUDE.md`, `/.gitattributes`, `/.gitignore`,
   `/.git-blame-ignore-revs` are all `export-ignore`.

**Consequence worth knowing before adding a directory:** the bundle lists are
explicit, so **a new top-level directory is excluded by construction** - it is
tracked, another agent gets it from the clone, and it never reaches a release.
A private or development document therefore belongs in a top-level directory of
its own, not under `docs/`, which ships. Putting it under `docs/` publishes it.

**What this does not do:** it does not keep anything out of the repository. A file
that is gitignored is not in the clone either, so another agent cannot continue
from it. `.gitignore` is for tool state - caches and scratch - and **not** for
documents. `AGENTS.md` and `CLAUDE.md` are therefore **tracked**, so a fresh clone
has them, and `export-ignore` alone keeps them out of a release. That is the
settled rule in all three repositories: **tracked, never shipped.**

## Merge rules

A merge is valid only when all five of these hold, and each one is checkable by
reading the pull request.

1. **The verdict comes before the merge.** The reviewer's verdict is a comment on
   the pull request, posted before the merge, never after it. A review that
   arrives after the merge it approved is not a review of that merge.
2. **An approving verdict names a commit, and covers the whole pull request.**
   A merge happens only on a head SHA that an approving verdict names. A verdict
   that asks for changes or only comments does not satisfy this rule. If the head
   moves after the verdict — a rebase, a fixup, one more commit — the old verdict
   does not carry and the reviewer looks again. A verdict covers the pull request
   at the head SHA it names, **body included**: if the body changes after the
   verdict, the verdict does not carry and the reviewer issues a new one. There
   is no body-only exception.
3. **The verdict is signed.** Every verdict ends with the reviewer's role,
   because every comment in this repository comes from the same GitHub account.
   The signature is the only thing that separates a review from an author's note.
4. **Author and reviewer are different.** Every merge has an author and a
   different reviewer, and no one reviews their own work. The author merges the
   pull request, with one exception: when the maintainer authors it, the owner
   merges it, or the maintainer merges it on the owner's explicit instruction
   recorded on the pull request. That instruction is the only way an author
   merges without a reviewer who is not the author, and it is on the record.

5. **A merge that leaves a stale copy of a changed number is not valid.** If a pull
   request changes a number, every document that quotes it is updated in the same pull
   request or references [`docs/SCOREBOARD.md`](docs/SCOREBOARD.md) instead. This is the
   verdict rule one level down: a number in two places, changed in one, is a wrong
   number in the other, and the check is the same shape - does the pull request leave
   the repository saying one thing or two.

The gate for an engine change is the reviewer's signed verdict plus the
maintainer's approval. An engine change does not wait for the repository owner's
approval: he has said directly that he does not have the time to approve each
one.

The owner is asked for exactly these, and nothing else: a release, a change of
scope or mission, anything that costs money, deleting data or a branch with
unmerged work, renaming, and a licence change.

## How this project is organised

**Rules, because each one is visible in a pull request, an issue or a document.**

1. **One owner of the plan.** Every agent reports to the maintainer. There is no
   lead level between them.
2. **One file, one editor.** Two agents never edit the same file at the same
   time. Work that would collide is sequenced or split by file, and a collision
   is visible in the pull request history when it happens.
3. **Run it, do not read it.** A result is checked by running it. A summary of a
   result is not a result.
4. **State outlives the agent.** An agent is closed when its task ends. State
   lives in issues, pull requests and documents, never only in an agent's
   memory.

**Advice, not rules, until each one has an artifact.**

- *A written brief before work starts.* Nothing in the repository records one
  today. It becomes a rule when the brief is an issue carrying the goal, the
  files the work may touch, done-when, and what it must return — or a line in
  the assignment that says the same thing.
- *Add an agent when work waits.* Nothing records how many agents there are or
  what work was waiting. It becomes a rule when the repository says where that
  count is kept.

## Pull requests

- Branch from `main` (`feat/<slug>`, `fix/<slug>`, `docs/<slug>`,
  `chore/<slug>`). Never commit directly to `main`.
- Stage explicit paths. Never `git add -A`. Keep scratch files under `/tmp`,
  never in the repository tree; a `zz-*` file in the repository root means this
  rule was broken.
- Keep a pull request to one concern. Separate refactors from behavior
  changes.
- Use Conventional Commit subjects (`feat:`, `fix:`, `docs:`, `test:`,
  `chore:`, `perf:`); release notes are generated from them.
- Add or update tests for any behavior change. New public items need Rustdoc.
- Fill in the pull request template, including the validation gate.
- Merge with a merge commit, never a squash, and record the resulting `main`
  commit in the pull request.
- When a change falsifies a claim elsewhere (a README bullet, the repository
  description), fix it in the same piece of work rather than leaving a
  contradiction.
- If an AI agent wrote part of the change, say so and name the commands that
  were actually run. The rules in this file bind it too.

## Reporting bugs and requesting features

Use the issue templates. For anything compatibility-related, include the host
OS and architecture, the Rust version (`rustc --version`), the commit or
release you tested, the exact command, and the full error text from
`getError`. Do not attach proprietary firmware, personal data, or
credentials.

## Review

The reviewer reviews and the maintainer merges, and they are never the same
person for one pull request. Expect a response within a week; a polite ping on
the pull request after that is fine. Reviews focus on correctness,
explicit failure paths, tests, and whether the documentation still matches
the code.

### Oracle check

`make oracle-check` runs every differential fixture under `qemu-aarch64-static` and compares the guest's full final state with the interpreter's: X0..X30, SP, NZCV and every mapped result region, byte for byte. It needs `clang`, `lld`, `binutils-aarch64-linux-gnu` and `qemu-user-static`, plus the dump that the dump test in `crates/translation-core/tests/differential.rs` writes (the Makefile passes its path as `ORACLE_DUMP`).

Each case gets one ELF: fixture regions become writable sections at their fixture addresses, the body links at 0x1000, and a generated `_start` clears the registers and NZCV, branches into the body, then writes the final register file, SP, NZCV and the mapped regions to stdout as a hex block.

What is not compared, and why the output names it:

- SP is compared as a delta (`entry_sp - final_sp`), because qemu-user supplies its own stack.
- The two `read-system-register` cases are excluded by name. The oracle cannot adjudicate a synthetic constant: the model's CTR_EL0 and DCZID_EL0 are values we chose, qemu reports the host's, so a disagreement is not evidence about the translation. Those cases stay in the differential harness, where they prove the translator and the interpreter agree on the constant we picked.
- A body with more than one `ret` is entered with X30 pointing at a trampoline that branches to the state dump, and its final `ret` is kept, so the body's own return and a callee's return both land where they would in place. A single-`ret` body has its trailing `ret` replaced by that branch instead, because its X30 is zero.
- A case whose body must be relocated because a fixture region occupies its page is reported NOT-COMPARABLE when the body is PC-relative.

A finding is a difference between the interpreter and qemu. Check the generated `.s` under `/tmp/oracle/` before believing one: the first nine findings, and two later ones, were harness defects.
