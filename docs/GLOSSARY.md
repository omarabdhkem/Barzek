# Glossary

<!-- run: ad86035, extended with the corpus vocabulary of 1 January -->

What the words mean. Three pages divide this job and they are deliberately not one
page: [`README.md`](../README.md) says who the project is in the field's words,
[`ORACLE.md`](ORACLE.md) names the method the differential harness uses, and this page
defines the terms a reader meets and has to infer. A README that opened with a
glossary would bury the sentence that matters, so the glossary is here and the README
links to it.

**Every entry says which project the word belongs to.** This repository shares its
vocabulary with two others - `Maabar`, a user-mode emulator, and `barzek-blood`, a
separate design study - and a glossary that defines a word this repository does not use
is worse than no glossary, because it tells a reader the engine does something it does
not. The tags are **(Barzek)**, **(Maabar)** and **(barzek-blood)**.

## How the entries were chosen

Not from a list of interesting words: from what a reader actually meets. The counts
below are occurrences of the term, case-insensitive, over `docs/` and `README.md` at
`6dc2ae1`:

```
grep -roi --include=*.md -F "<term>" docs/ README.md | wc -l
```

| term | occurrences | note |
| --- | --- | --- |
| `body` | 286 | the count includes the body of a document or a pull request, not only the code sense |
| `entry` | 83 | two senses, both listed below |
| `code map` | 32 | |
| `DBT` | 4 | |
| `user-mode` | 4 | |
| `cross-ISA` | 8 | |
| `binary translation` | 8 | |
| `oracle` | 66 | the field's precise phrase, `interpreter as semantic oracle`, appears **0** times before the change this page lands with |
| `differential testing` | 0 | |
| `application compatibility layer` | 0 | |
| `fall-through` | 3 | |
| `residency` | 3 | |
| `cache version` | 2 | |
| `lazy body discovery` | 2 | the exact phrase `lazy discovery` appears 0 times, because the page's title is the longer one |
| `chain slot` | 0 | not this repository's word; see the last section |
| `Maabar` | 0 | |
| `barzek-blood` | 0 | |

The two largest counts are the point. `body` and `entry` are what a reader meets most
and has to infer, and they are the entries that earn their place here; the exotic words
are the ones a reader is least likely to need.

## The field's words

**Dynamic binary translation (DBT)** *(Barzek)* - translating guest instructions into
host instructions ahead of execution and caching the result, rather than interpreting
each instruction every time it runs. This engine is a DBT: it emits x86_64 for one
AArch64 function and stores the emitted block under a cache key. The literature this
project reads it against is in [`DBT_LITERATURE.md`](DBT_LITERATURE.md).

**User-mode** *(Barzek)* - the engine runs one process's code inside that process. There
is no kernel underneath it, no guest page tables, no device model: it loads a shared
object, maps it into a guest range, and calls a function in it. A system emulator would
have all three, and this project is not one.

**Cross-ISA** *(Barzek)* - the guest and the host are different instruction sets, here
AArch64 and x86_64. It is the reason the engine exists; same-ISA virtualisation is a
different problem with a different literature.

**Differential testing** *(Barzek)* - running the same input through two implementations
and comparing the answers. The suite that does it here is
`crates/translation-core/tests/differential.rs`, and the harness for whole functions is
[`ORACLE.md`](ORACLE.md)'s.

**The interpreter as a semantic oracle** *(Barzek)* - differential testing where one
side is treated as the authority on what the instruction means. The phrase carries its
own caveat, which is the reason to use it: **an oracle can be wrong in the same
direction as the thing it checks.** Both sides of this project's differential are ours,
so when the reference interpreter is wrong the translator inherits the same wrong
answer, the two agree, and the harness goes green while the engine is broken. That
happened on 2026-12-24 with `CTR_EL0` and `DCZID_EL0`. `docs/ORACLE.md` is where the
outside oracles - qemu user-mode and real hardware - are described, because they are the
only thing that can disagree with an interpreter we wrote.

**Application compatibility layer** *(Barzek)* - the market category: software that lets
binaries built for one platform run on another. Android's `NativeBridgeItf` is the
interface this project implements, so a library built for ARM64 can be loaded into an
x86_64 Android process. `Maabar` is not one: it is an emulator, and the distinction
below is the one that matters.

**Translation, not emulation** *(both)* - a translator emits host code once per guest
body and caches it; an emulator interprets, or translates per block at run time and
throws the result away. Barzek is a translator with a reference interpreter beside it
for testing; Maabar is user-mode emulation of the `qemu-user` family. The word
"emulator" in this repository's prose usually means Maabar, not Barzek.

## This engine's own words

**body** *(Barzek)* - the bytes of one function, at the address the loader gave it, as
the code map holds them. A body is what the translator is handed and what a call or a
branch is resolved against; it is not a basic block, and it is not "a function" in the
symbol-table sense, because a body can exist at an address no symbol names (an
`.eh_frame` FDE start). A body is **split at its call sites**, so the dispatcher can
re-enter the caller at the instruction after a call. Source:
`crates/translation-core/src/guest/code_map.rs`.

**entry** *(Barzek)* - two different things, and the collision is worth knowing about.
1. A place execution may enter: the dispatcher enters a **body start** only, and a
   computed address that lands in the middle of a body is refused rather than entered.
2. A row in a register or a table - a `CLAIMS.md` row, an entry in the persistent code
   cache, an entry in `scripts/corpus.lock`.

The code map's own word for a region is a **body**, not an entry, and the cache's unit
is a function. When this repository says "entry point" it means sense 1.

**code map** *(Barzek)* - the address-to-bytes map the translator works against,
`CodeMap` in `crates/translation-core/src/code_map.rs`: one region per function an image
defines, plus the GOT slots the loader bound and the value it wrote there. Built by
`code_map_for` from the symbol table and from every `.eh_frame` FDE start, because a
stripped image keeps its unwind tables and a symbol with no size has no body. A map
built this way answers "what code lives at this address"; it does not answer "will this
translate", which is the translator's refusal to give. See
[`TRANSLATION_MODEL.md`](TRANSLATION_MODEL.md) and [`SYMBOLS.md`](SYMBOLS.md).

**translation unit** *(Barzek)* - one function. The translator is handed a function's
bytes and either emits a block for the whole function or refuses it.

**basic block** *(Barzek)* - a maximal run of instructions with one entry and one exit,
the unit of lowering inside a function. The **leaders** are the first instruction of the
function, the target of every branch inside it, and the instruction after every branch.

**fall-through** *(Barzek)* - the path taken when a conditional branch is not taken. In
this translator it is simply the next basic block: a block ends at its branch, so the
fall-through is a separate block with its own entry. The word appears in the speed
discussion in [`SPEED_GAP.md`](SPEED_GAP.md), where a design that continues compiling
along the fall-through instead of ending the region is compared against what this engine
does.

**dispatch stub, dispatcher** *(Barzek)* - a call (`BL`) is emitted and resolved at run
time through a dispatch stub, so a callee that cannot translate fails when the call is
made, naming its target, rather than removing its caller from the translated set. An
indirect branch (`BR`, `BLR`) hands its register to the dispatcher, which enters a body
start and refuses anything else.

**refusal** *(Barzek)* - an explicit failure with a name, never a silent fallback: an
unsupported word is `UnsupportedInstruction` naming the encoding, a branch to an address
the map does not hold is `InvalidBranchTarget` naming the address. The word is used
throughout `docs/` for "the engine said no, and said why", and a refusal is a fact about
the engine rather than a gap in the measurement.

**residency** *(Barzek)* - a guest value living in a host register across instructions or
across a region boundary, instead of being reloaded from memory each time. **This engine
has none**: every guest register lives at a fixed offset in the frame and is loaded and
stored around the instructions that use them, and NZCV has exactly one representation, a
byte in the frame. That is why the speed work discusses residency as a technique it does
not have rather than as a property it has.

**cache version** *(Barzek)* - `TRANSLATOR_CACHE_VERSION` in
`crates/translation-core/src/translator.rs`, part of the persistent code-cache key. Any
change to the emitted x86_64, or to the set of lowered instructions, bumps it in the same
commit; a block cached under the old lowering otherwise keeps answering with the old
result and the fix appears to do nothing.

**step budget** *(Barzek)* - the bound on how long a guest body may run, charged once per
basic block by that block's instruction count, at the block entry.

**share** *(Barzek)* - a word this repository uses for two different fractions, and the
one thing to know about it is that the two are never interchangeable. **Say which one.**
If a page says "the share" without qualifying it, it is wrong or it is ambiguous.

**translate share** *(Barzek)* - the fraction of a population whose functions **lower**:
the translator emitted a block for them. This is the census's figure, and
[`COVERAGE.md`](COVERAGE.md) owns it - 20.8% of 9,325 across the five pinned libraries,
1,942 functions, at `9953b4f`. It says nothing about whether anything runs.

**run share** *(Barzek)* - the fraction of a population whose functions **entered, ran and
matched** the reference engine: 1,622 of 9,325 at run 53148064326, 17.4%. Printed by
`scripts/run-share-corpus.py`, it belongs to a run id rather than to a date, because the
exclusions move between runs. It is a lower bound on correctness, not a share of
functions that work. [`MILESTONE-NEXT.md`](MILESTONE-NEXT.md) owns it until
[`COVERAGE.md`](COVERAGE.md) carries a row that says which question it answers.

**loss** *(Barzek)* - a corpus function that did not reach a comparison because it faulted
or its translation was refused. A loss is `faulted + refused`, and it is **not** every
function missing from the share: a function the oracle would not answer for was never
measured and is excluded rather than lost. Source: the class table in
[`MILESTONE-NEXT.md`](MILESTONE-NEXT.md).

**class** *(Barzek)* - what a loss is attributed to, from the reason string the harness
printed: `input set`, `engine`, `no body in the map`, `harness` and `ambiguous`. A class
is a claim about a reason string, not about what the function did, which is why
`ambiguous` exists: a fault inside a region the guest was given can be a garbage argument
or a mis-translation, and the output does not say which. `unclassified` is the residual -
the losses no printed reason reached - and it is not clamped: the report fails rather than
publishes when the classes place more losses than the corpus has. `harness` reads zero by
construction, because a reason that blames the reference engine belongs to an exclusion
and an exclusion is not a loss.

**no body in the map** *(Barzek)* - a loss whose reason is a call or branch to an address
no region of the code map covers, so the callee was never offered to the translator. It
is a unit-construction gap rather than a translator gap, and it is the largest single
class: 3,369 of 7,672 losses at run 53148064326.

**engine gap** *(Barzek)* - a loss whose reason is an instruction or mechanism the engine
lacks: 282 of 7,672 at the same run. The word matters because it is the only class that
moves when the translator improves rather than when the harness or the units change.

**instrument** *(Barzek)* - the thing that produces a number, as distinct from the thing
the number is about: the harness, the oracle, the report and the parse between them. This
repository says when a number was the instrument rather than the engine, because in one
afternoon three were - a truncated class list, a class line read as a bucket name, and a
clamp that hid a table that could not be true - and each looked like a finding about the
engine until it was checked.

**exclusion** *(Barzek)* - a function the harness could not compare because the reference
engine died on it. Exclusions are counted in the share row's `not compared` column and
named with their reason, and they are neither losses nor matches; their count moves
between runs, which is why the run share is quoted with the run id and not as a constant.

## Words this repository does not use

**chain slot** *(Maabar, barzek-blood)* - appears **0** times in this repository's
`docs/` and `README.md`. It belongs to the sibling projects' vocabulary and this page
does not define it, because defining it here would describe a mechanism Barzek does not
have.

**Maabar** *(Maabar)* - a separate repository: user-mode emulation of the `qemu-user`
family, built on this engine as a library. Its own vocabulary - and its
`docs/ENGINE-FINDINGS.md`, the register of what building against the engine turned up -
belongs there, not here.

**barzek-blood** *(barzek-blood)* - a separate repository, a design study. Its words are
its own.

**How to add a term.** Add it here only if this repository uses it. Say which project it
belongs to, keep the definition to one or two sentences, and point at the page that
explains it in full rather than explaining it twice: a glossary that argues is a
specification, and two documents that explain one mechanism will disagree within a
month.
