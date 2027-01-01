# Inter-function calls (M3): specification

## Goal

One question, answered with data: **once a call may leave the function body, what
share of the functions the blocker report finds blocked on a call actually
lowers, and does a call reach the address it should, and return from it?**

The report gives two predictions, and they are different numbers because they
count different things:

- **49.5%, sole cause, on the instrument this page now cites.** 1,829 functions
  are blocked on `BL` to another function and nothing else, 1,216 on a branch
  leaving the function and nothing else, and 281 on `BR`/`BLR` and nothing else:
  3,326 functions, 35.7% of the corpus, added to the 1,292 that lower, which is
  4,618 of 9,325. A working call mechanism should land all of them, because
  on the cause table's reading nothing else in their bodies stands in their way,
  which is a claim about the instrument and not about the corpus: the conditions it
  rests on are with the steps table. The three counts are `docs/COVERAGE.md`'s
  cause table at `247ec72`, which `python3 scripts/blocker-report.py` prints. On a
  tree where those words decode the `BR`/`BLR` row reads 260, the same arithmetic
  gives 3,305 and 4,597, and step 1 records why the row moves. Step 2 builds the
  first two of those causes and step 3 the third, so the projection is
  1,292 + 1,829 + 1,216 = 4,337 for step 2 and 4,618 for step 3. Both are
  projections from the cause table rather than predictions, and the conditions
  they rest on are stated with the steps table. **No head has produced 4,337,
  under either instrument.** It is what the cause table at `247ec72` implies. Two
  heads have been measured twice: the eager head `ec42e8d` (not an ancestor of this
  branch) came in below its own control, and the step-2 head `7e8a4bf`, which is not
  an ancestor of this branch either, came in above it. Both pairs are recorded at
  step 7 with their heads and the command, and this page does not restate them.
  4,337 is a projection, not a state any milestone has reached.
- **62.3%, the three call causes together.** The same three causes, but also
  counting the functions that carry two or three call causes at once, which is
  the greedy order's step 3: 5,814 functions. Those only unblock when every call
  cause is fixed together, which is what this milestone does, so this is where
  the milestone ends if the mechanism works completely.

**The floor sits between the two, and that is a change from what this page said
before the instrument changed.** 50.0% of the corpus, 4,663 functions, is the pass
condition. It is 45 functions above the sole-cause path, so a mechanism that lands
only the sole-cause functions does not reach it, and it is 1,151 below the
three-causes figure, so what separates the two is the multi-cause population.
Under the previous instrument the same page put the sole-cause prediction at 53.4%
and set the floor under it; on the current instrument the sole-cause path is 49.5%
and the floor is a bar it misses rather than a cushion beneath it. The floor itself
is unchanged: it was fixed before the work started, and this page does not move it.

## The base moved: the projection at `9953b4f`, and why it is not the old one plus a difference

The two predictions above are the projection at `247ec72`, from a base of 1,292. That
record stands. This section is the same question asked at the current head, and it
replaces the arithmetic, not the record.

**The base is 1,942 of 9,325 (20.8%) at `9953b4f`**, measured 2026-12-29 with
`python3 scripts/blocker-report.py` over the corpus pinned in `scripts/corpus.lock`
(`libc6 2.41-12+deb13u5`, `.deb` SHA-256
`0966fc3da1a26cc57647c68b5736f791b6e7eb498173a7993f63b6c89b4ed4f5`; the other four
digests are in `docs/COVERAGE.md`'s 2026-12-29 table). That is 650 functions more than the
1,292 above, across a tree with 617 commits between the two, and this page does not
attribute the 650 to any one of them: what is measured is the net movement of the census.
The call mechanism is not part of that movement, and that is checkable rather than
assumed - it merged at `d8fb7d8` on 2026-12-26 at 03:20, and `git merge-base --is-ancestor
d8fb7d8 247ec72` confirms that commit is inside the tree the 1,292 was measured on, so the
mechanism's effect is already in the old base.

**The cause table at this head reads differently, in the direction that matters here.**
Sole-cause functions: 3,036 blocked on `BL` to a target with no body in the unit, 1,457 on
a branch leaving the unit, and 6 on `BR`/`BLR`. The sole-cause arithmetic is therefore
1,942 + 3,036 + 1,457 + 6 = **6,441 of 9,325, 69.1%**, against 4,618 in the same form
above.

**The 4,499 sole-cause functions at this head are not the 3,326 above plus anything.**
They are a fresh census over a different tree, and they grew while the base grew: a change
that removes one cause moves a function whose only remaining blocker is a call into the
sole column, so the sole count rose from 3,326 to 4,499 even as 650 functions left the
blocked set entirely. The two movements are the same movement seen from two sides, which
is exactly why the old population and the new base cannot be added.

**What cannot be answered from the record, and is therefore not printed as a sum.** Whether
any of the 1,829 functions the old projection named have already lowered cannot be
recovered: the JSON at `1fb4d3a`, which is the documented rerun point for the 1,292 row,
carries the cause table's totals and one example per cause, not per-function attribution.
Adding 3,326 to 1,942 would add two overlapping sets and count some functions twice, so
this page does not do it. The honest form of the projection is the one the tool prints
over the functions blocked *now*, which is the greedy order:

| step | fix | adds | running total of 9,325 |
| --- | --- | --- | --- |
| 1 | direct call (`BL`) to a target with no body in the unit | +3,036 | 4,978 (53.4%) |
| 2 | direct branch (`B`/`B.cond`/`CBZ`/`TBZ`) outside the unit | +2,643 | 7,621 (81.7%) |
| 3 | indirect branch or call (`BR`/`BLR`) | +887 | 8,508 (91.2%) |

Each running total is 1,942 plus the greedy additions up to that step, which is how
`docs/COVERAGE.md` prints the same table at its own commit; the additions are the run's
own `greedy` field, not arithmetic done here.

**The floor is unchanged and its meaning has moved.** 4,663 of 9,325, 50.0%, was fixed
before the work and this page does not move it. At `247ec72` the sole-cause path was 4,618
and missed it by 45, which is why the page said a sole-cause mechanism does not reach the
floor. At `9953b4f` the sole-cause path is 6,441 and clears it by 1,778 - not because the
call contract got larger, but because the base grew by 650 and the census was taken again.
A reader comparing the two should compare the two censuses, not the two floors.

## What exists today, and what each part cannot do

**This section is the state when the specification was written, before M3 landed, and it
is kept as that record.** The code has moved: the call mechanism is on `main`, so a
branch may leave its body when the map holds the target, `BR` and `BLR` decode and lower
through the dispatcher, and a call can return to a different body. The three bullets
below that describe the one-body rule are therefore history rather than the current
behaviour; `docs/TRANSLATION_MODEL.md` states the current rule, and
`crates/translation-core/tests/cross_function_return.rs` and the `BR`/`BLR` cases in
`tests/differential.rs` are what demonstrate it. The rest of the page - the goal, the
projection and the steps - is unchanged by that, and the projection's base is
recomputed at the head in the section above.

- `crates/translation-core/src/translator.rs`, `discover_basic_blocks` and
  `resolve_branch_target`: every branch, `BL` included, must land inside the body
  being translated. A target outside is `InvalidBranchTarget`. This is why a
  function that calls anything is refused, and it is the whole of the 1,829 that
  the cause table at `247ec72` attributes to a direct call and nothing else.
- `crates/translation-core/src/translator.rs`, `emit_return_dispatch` (lines
  1896 to 1915, read from the code, not yet demonstrated by a failing test):
  `RET` is lowered to a dispatch that reads `X30`, leaves to the host when it is
  zero, and otherwise jumps to whichever label in the *same* block carries that
  offset. That is the right rule for a call that stays inside one body, and it is
  what `NESTED_CALL` exercises. Its limit is scope, not correctness: the dispatch
  resolves an offset inside one body, so a return from a *different* translated
  body has no resolution today — the address names no label in the callee's own
  block, and the dispatch falls through to the **step-budget fault**
  (`STEP_BUDGET_FAULT = 2`, `translator.rs:78`), not the branch-target fault,
  which is 1.
- `crates/translation-core/src/interpreter.rs`: `BranchLink` writes `LR` and
  validates the target against the instruction count of the single function it
  was handed. It carries the same one-function assumption, so it cannot be the
  oracle for a call until it carries the same contract.
- `crates/translation-core/src/arm64.rs`: `BR` and `BLR` were not decoded when this
  was written. They decode now, and the M3 indirect step lowers them, which is what
  that step was for.
- `crates/proxy-bridge/src/elf.rs`: the loader applies relocations (M1) and can
  answer `symbol` and `code_for` for one symbol at a time. There is no map from an
  address to the code that lives there, which is what a call needs.
- `crates/proxy-bridge/src/abi_bridge.rs`: `create_translated_trampoline` wraps
  one translated block for a host call. There is no path from a block back into
  another block.
- `crates/translation-core/tests/differential.rs`: a call is already covered
  **inside one body** — the `NESTED_CALL` fixture does `bl +12` into a callee that
  sits later in the same byte range and returns with its own `ret`, and both
  rets are exercised. What is missing is a callee **outside the caller's byte
  range** and an **indirect call**, which are the two shapes this milestone adds.
- `scripts/oracle-harness.py`: one body per case, linked at one address. It has no
  way to express a second body yet.

## Scope

May change: `translator.rs`, `interpreter.rs`, `backend.rs` (the contract types),
`arm64.rs` (decoding `BR`/`BLR`), `crates/proxy-bridge` (address resolution and
the call path), `tests/differential.rs` and a new call fixture,
`scripts/oracle-harness.py` (a two-body case), `docs/`.

May not change: `elf.rs` relocation semantics (M1, landed and measured), the
syscall surface (M4), thread-local storage (M5), register allocation (M6), the
crate version. `TRANSLATOR_CACHE_VERSION` is bumped, because lowering changes.
The `is_supported` refusal list stays exhaustive: a word the decoder refuses is
still a generator bug, and every new acceptance is added to the list of what is
supported rather than the list of what is not.

## Step 0: the foundation still works

Nothing is built on top of a broken base:

1. `cargo test --workspace --locked` green at the branch point, run here rather
   than inferred from CI.
2. The blocker report reproduces its recorded numbers:
   `python3 scripts/blocker-report.py --library libc6` is the command behind the
   238 of 2,683 that `docs/COVERAGE.md` records at `247ec72`.
3. The one-function path still translates: the existing differential fixtures
   pass unchanged, including `NESTED_CALL`.
4. **The baseline is recorded before anything changes:** 1,292 of 9,325 functions
   lower at `247ec72`, and that number is the line a regression is measured
   against.
5. The refusal is confirmed rather than assumed: a two-function object where the
   first calls the second is refused today with `invalid ARM64 branch target`,
   and that refusal is recorded as the before number for step 2.

If any of the five fails, stop and report it rather than adjusting the milestone.

## The call contract

This is the part that has to be written down before any of it is built, because
it replaces a contract the whole engine currently assumes.

1. **A body is entered at an address.** Translation takes a code map (address to
   bytes, one entry per loaded object) instead of only a byte slice. A block is
   identified by its start address.
2. **A direct call inside the image, outside the body,** lowers to a call into
   the block for that address, translated on demand and cached by address.
   `LR` receives the address of the following instruction, as the architecture
   says. The unit translated on demand is not only the entry body: it carries the
   bodies the entry calls or branches to and the bodies those calls return into,
   up to a bounded number, so that a call and a return inside it are jumps rather
   than an exit the dispatcher re-enters. The bound and the fallback are part of
   this item rather than an optimisation beside it: past the bound a call
   dispatches as before, and if any body in the unit refuses, the unit is the
   entry body alone. That fallback is what keeps item 2's own property - a caller
   is judged on its own body - true under the wider unit.
3. **A call outside the loaded image is refused by name**, never executed:
   `CallTargetOutsideImage { target }` when the address is known to be outside
   every mapped region at translation time, and a runtime refusal naming the
   address when it is only known then. Refusal is a value the caller can act on,
   not a panic and not a jump.
4. **An indirect call is resolved through the code map.** `BR`/`BLR` read the
   register, and the resulting address must resolve. What a PLT stub does on
   AArch64 is `adrp`/`add`, `ldr` from the GOT, `br`; the loader already wrote
   the GOT entry (M1 applies `GLOB_DAT` and `JUMP_SLOT`), so the loaded address
   is the bound one. A GOT slot that is still zero is refused by name:
   `UnresolvedCallTarget { slot }`. Lazy binding through `_dl_runtime_resolve`
   is out of scope and is refused, not emulated.
5. **The return rule.** `BL` writes `X30`. `RET` returns to `X30`, from any
   function, including one in a different translated body. `X30 == HOST_FRAME`
   (`u64::MAX`, which is not a guest address) is the outermost return, and it
   leaves to the host with no fault; `call` writes that value into `X30` before
   it enters the root, so a guest that returns to zero is returning to an address
   no body starts at and faults like any other. Any `X30` that resolves to no
   block is an **explicit error**: a named refusal with a value the caller can
   act on, the same standard as every other refusal in this contract — never a
   fallthrough, never a silent exit to the host, never a jump to zero.
   The addresses a return may legally name are exactly the instruction after a
   call in the unit: a return to the end of a body, or to an instruction inside
   one that no call returns to, is refused the same way, by both backends.
   A refusal or a budget fault raised inside a callee propagates back to the host
   as a value, never as a jump into the caller's code, so a caller cannot resume
   at an address it never reached.

   **What works today, before what does not:** a return inside one body.
   `emit_return_dispatch` reads `X30`, leaves to the host when it is
   `HOST_FRAME`, and otherwise jumps to whichever in-body label carries that
   offset. `NESTED_CALL` in the differential suite exercises exactly that: a
   `bl` to a callee later in the same byte range, and two `ret`s.

   **What does not:** a return from a different body. The dispatch resolves an
   offset inside the one body being translated, so a callee's `X30` — an address
   in the *caller's* block — names no label the callee can jump to.

   **What it reports today, which is the wrong error:** a return to an unknown
   `X30` does not reach the branch-target fault. It reports the **step-budget
   fault**, `STEP_BUDGET_FAULT = 2` (`translator.rs:78`); the branch-target fault
   is 1. Anyone debugging this will be told the budget ran out. The contract
   requires the named refusal above instead, and that mismatch is part of what the
   implementing PR fixes.

   **Evidence, not a reading.** On main at `39a63f4`:

   ```text
   $ cargo test -p translation-core --test cross_function_return
   running 1 test
   test a_callee_in_another_body_returns_to_its_caller ... FAILED
   panicked at crates/translation-core/tests/cross_function_return.rs:40:10:
   a caller whose callee is a separate body should lower: InvalidBranchTarget { target: 20 }
   test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
   ```

   The caller is `stp x29, x30, [sp, #-16]!; bl +16; ldp x29, x30, [sp], #16; ret`
   and its callee, `movz x0, #123; ret`, sits 16 bytes past the end of the
   caller's body. That test is not committed here; it lands in the pull request
   that makes it pass, so it is never a skipped or ignored test sitting in a
   documentation change.

6. **One budget for the whole call chain, and the stack guard as the other
   bound.** The step budget is not re-issued on entry to a callee: nested
   entries share the budget of the call chain that entered them, so recursion
   cannot refresh its allowance per level. A call is a jump inside the same host
   frame, not a host call, so a chain grows no host stack and there is nothing
   for a depth counter to protect. What bounds a chain that never returns is
   therefore the shared budget together with the guest stack guard: a recursion
   that never returns walks `SP` out of mapped memory and faults on the stack
   write, and one that returns but never ends spends the shared budget.

   **The code does this.** A block does not call the next block: it returns the
   guest address the chain continues at, and the dispatcher loop in
   `TranslationRuntime` enters that address in the frame it already occupies. A
   call and a return are both a block exit and a loop iteration, so a chain of any
   depth costs one host frame, and a dispatched callee's `RET` re-enters its caller
   at the instruction after the call. #188 landed it, with the 200-level chain
   that used to abort on a 128 KiB thread stack now finishing on it.

   **One requirement comes with it, and it is on whoever builds a map.** The loop
   enters only an address the map names as a body, because entering a block at a
   mid-body address would run a plausible wrong program instead of faulting. A
   return address is inside its caller's body, so a map has to name a body at
   every address execution can enter, which means splitting a body at its call
   sites, the same split the per-block analysis already makes. An address outside
   every region is the call-target fault with the refusal naming it; an address
   inside a region that no body starts at is the branch-target fault.

   A separate depth limit is deliberately not part of this contract. It would add
   a third bound on a chain the first two already bound, and a named "too deep"
   refusal needs its own fault code — today the host boundary reports every fault
   other than the step budget as a guest memory fault (#90), so that error would
   arrive mislabelled, which is worse than the fault it replaces.

7. **Tail calls are resolved by the same mechanism.** A `B` whose target is
   outside the body enters the target block without writing `LR`. They are in
   scope because the report's cause table at `247ec72` puts 1,216 functions on
   that cause and nothing else, and because leaving them out would leave the
   second-largest cause untouched while the machinery for it is already there.
8. **The cache key includes the code map.** A block lowered for one image is not
   valid for another; the persistent cache key gains the image digest it was
   lowered against.
9. **The interpreter carries the same contract**, so that it remains the oracle
   for the translator rather than a second, differently-behaved model.

## Step 1: what it is

**It decodes two words, and both stay refused.** `BR Xn` is `0xd61f0020 | Rn << 5`
and `BLR Xn` is `0xd63f0020 | Rn << 5`; each becomes one instruction variant
carrying the register number, and the interpreter executes it, because a word
enters the translator only with a differential test against the interpreter
(ground rule 1). The translator keeps refusing both, and the refusal names `BR`
or `BLR` and the register it would jump through. Decoding is not permission to
execute an address the engine has not resolved: the criterion's third sentence is
that "a call to an address outside the loaded image is refused by name rather than
executed", and an unresolved register is the shape that sentence is about.

**Nothing newly lowers, and that is the step's measure.** A body containing
`blr x1` is refused before this change as an unsupported word, and after it as an
indirect call through a register the engine cannot resolve. The census row moves
from the decoder bucket to a translator bucket; it does not become coverage. No
lowering changes, so the `TRANSLATOR_CACHE_VERSION` bump the Scope paragraph ties
to lowering does not apply here.

**The per-function record travels with the decode, and it is the part that cannot
wait.** `blocker-report.json` carries per-cause counts and one example per cause.
It does not carry `(library, symbol, offset, cause set)` for a blocked function,
so a set of blocked functions cannot be named from it. The moment the decoder
accepts these words the row stops being a decoder row and its name changes, and
the functions it counted can no longer be re-identified. The record is added in
the same change as the decode for that reason: a decode landed alone destroys the
only measurement of what it was worth.

**What "blocked on `BR`/`BLR` and nothing else" means, as a set.** The unit is the
corpus of 9,325 exported functions from the five objects `scripts/corpus.lock`
pins, each offered to the translator twice: as a body of its own, and as a unit
with the function at every direct `bl` target that is a function in the same
library, one level deep; a function counts as lowered when either offer is
accepted. A function is **in the set** when the report refuses it and every cause
the report attributes to that refusal is the indirect branch or call. One other
cause, in the function's own body or in a callee the unit included, puts it
outside the set. That is what "sole" means on this page, and it is why the sole
and affected columns are different numbers: a function with two causes is not
unblocked by fixing one of them.

**The two figures this step is aimed at, and where each comes from.** The row is
**281 sole and 992 affected**, in `docs/COVERAGE.md`'s cause table under "Result,
measured 2026-12-26 at `247ec72`", produced by `python3 scripts/blocker-report.py`,
which is the command that page records and the commit it records it at; the figure
is cited rather than re-measured here because this page cannot run the report. The
**291** is the same row under the previous instrument, which declared a call a
cause without asking the translator: `docs/COVERAGE.md` carries both rows and
records the re-attribution that moved the affected column from 828 to 992, and the
reason. The ten functions between 291 and 281 are that re-attribution's, because a
function whose callee carried a blocker is no longer sole. Both are the same row
of the same table at different instruments, not two claims about the corpus.

**The row moves when these words decode, and the page records the movement rather
than the older figure alone.** On the code branch that decodes them, at
`1f7f342`, the head of the branch #156 merged, which is an ancestor of main and
not its tip, the same instrument reads **260 sole and 992 affected** for this row,
and eleven other rows' affected counts rise with it. The mechanism is the
instrument's own stop condition: `reachable()` in
`crates/proxy-bridge/examples/real_coverage.rs` stops walking a body at a word the
decoder refuses, so once `BR` and `BLR` decode the walk continues past them into
code it never counted. Part of the 281 was therefore an artifact of where the
instrument stopped, not a property of the corpus. On that reading the sole-cause
path is 4,597 functions, 49.3% of 9,325, which is 66 below the floor rather than
45: the floor is further out of reach, not closer, and the floor itself is
untouched.

**How many encodings the two mnemonics have in the corpus.** 33, 8 `BR` and 25
`BLR`, counted inside exported function ranges at `ac587fc` by:

```sh
python3 - <<'PY'
import bisect, re, subprocess

LIBS = ['libc.so.6', 'libz.so.1.3.1', 'libsqlite3.so.0.8.6', 'libssl.so.3', 'libstdc++.so.6.0.33']
BR, BLR = (0xd61f0000, 0xfffffc1f), (0xd63f0000, 0xfffffc1f)
seen = {'BR': set(), 'BLR': set()}

for lib in LIBS:
    data = open(lib, 'rb').read()
    sections = subprocess.run(['readelf', '-SW', lib], capture_output=True, text=True).stdout
    execs = []
    for line in sections.splitlines():
        m = re.match(r'\s*\[\s*\d+\]\s+(\S+)\s+\S+\s+([0-9a-f]+)\s+([0-9a-f]+)\s+([0-9a-f]+)\s+\S+\s+(\S*)', line)
        if not m:
            continue
        name, addr, off, size, flags = m.group(1), int(m.group(2), 16), int(m.group(3), 16), int(m.group(4), 16), m.group(5)
        if 'X' in flags and size:
            execs.append((addr, off, size))
    syms = {}
    for line in subprocess.run(['readelf', '-sW', lib], capture_output=True, text=True).stdout.splitlines():
        f = line.split()
        if len(f) < 8 or f[3] != 'FUNC' or f[6] == 'UND':
            continue
        try:
            value, size = int(f[1], 16), int(f[2], 16)
        except ValueError:
            continue
        if size:
            syms[f[7].split('@')[0]] = (value, size)
    ranges = sorted((v, v + s) for v, s in syms.values())
    starts = [r[0] for r in ranges]

    def in_exported(a):
        i = bisect.bisect_right(starts, a) - 1
        return i >= 0 and ranges[i][0] <= a < ranges[i][1]

    for addr, off, size in execs:
        body = data[off:off + size]
        for i in range(0, len(body) - 3, 4):
            if not in_exported(addr + i):
                continue
            word = int.from_bytes(body[i:i + 4], 'little')
            for name, (value, mask) in (('BR', BR), ('BLR', BLR)):
                if word & mask == value:
                    seen[name].add(word)

print(f"distinct BR encodings: {len(seen['BR'])}")
print(f"distinct BLR encodings: {len(seen['BLR'])}")
print(f"distinct encodings of the two: {len(seen['BR']) + len(seen['BLR'])}")
PY
```

```text
distinct BR encodings: 8
distinct BLR encodings: 25
distinct encodings of the two: 33
```

**The indirect branch is where direct calls go, which is why this row is worth a
step of its own.** Run at `ee76c6b`, in a directory holding the five objects
extracted from `scripts/corpus.lock`:

```sh
python3 - <<'PY'
import bisect, re, subprocess

LIBS = ['libc.so.6', 'libz.so.1.3.1', 'libsqlite3.so.0.8.6', 'libssl.so.3', 'libstdc++.so.6.0.33']
BL, BRX17 = 0x94000000, 0xd61f0220
sites = stubs = entries = end_in_br = 0

for lib in LIBS:
    data = open(lib, 'rb').read()
    sections = subprocess.run(['readelf', '-SW', lib], capture_output=True, text=True).stdout
    execs, plt = [], None
    for line in sections.splitlines():
        m = re.match(r'\s*\[\s*\d+\]\s+(\S+)\s+\S+\s+([0-9a-f]+)\s+([0-9a-f]+)\s+([0-9a-f]+)\s+\S+\s+(\S*)', line)
        if not m:
            continue
        name, addr, off, size, flags = m.group(1), int(m.group(2), 16), int(m.group(3), 16), int(m.group(4), 16), m.group(5)
        if size and 'X' in flags:
            execs.append((addr, off, size))
        if name == '.plt':
            plt = (addr, addr + size)
    for addr, off, size in execs:
        if plt and addr == plt[0]:
            body = data[off:off + size]
            for i in range(0, len(body) - 15, 16):
                entries += 1
                if int.from_bytes(body[i + 12:i + 16], 'little') == BRX17:
                    end_in_br += 1
    syms = {}
    for line in subprocess.run(['readelf', '-sW', lib], capture_output=True, text=True).stdout.splitlines():
        f = line.split()
        if len(f) < 8 or f[3] != 'FUNC' or f[6] == 'UND':
            continue
        try:
            value, size = int(f[1], 16), int(f[2], 16)
        except ValueError:
            continue
        if size:
            syms[f[7].split('@')[0]] = (value, size)
    ranges = sorted((v, v + s) for v, s in syms.values())
    starts = [r[0] for r in ranges]

    def in_exported(a):
        i = bisect.bisect_right(starts, a) - 1
        return i >= 0 and ranges[i][0] <= a < ranges[i][1]

    for addr, off, size in execs:
        body = data[off:off + size]
        for i in range(0, len(body) - 3, 4):
            word = int.from_bytes(body[i:i + 4], 'little')
            if word & 0xfc000000 != BL or not in_exported(addr + i):
                continue
            sites += 1
            imm = word & 0x03ffffff
            if imm & 0x02000000:
                imm -= 0x04000000
            if plt and plt[0] <= addr + i + imm * 4 < plt[1]:
                stubs += 1

print(f"distinct direct call sites inside an exported range: {sites}")
print(f"of those, to a .plt stub: {stubs} ({100 * stubs / sites:.1f}%)")
print(f".plt entries of 16 bytes: {entries}, ending in br x17: {end_in_br}")
PY
```

```text
distinct direct call sites inside an exported range: 35096
of those, to a .plt stub: 25060 (71.4%)
.plt entries of 16 bytes: 3259, ending in br x17: 3247
```

Every PLT call stub in the corpus ends in `br x17`; the 12 entries that do not are
not call stubs (the first two of each object's `.plt`, and the last two of
libstdc++'s). So an indirect branch sits at the end of 3,247 of the corpus's 3,259
sixteen-byte `.plt` entries, and 25,060 of the 35,096 distinct direct call sites
inside an exported function's range reach one of them.

`docs/COVERAGE.md` records the same census twice: 35,019 calls counted once per
measured name, and 31,990 over distinct call-site addresses, the difference
between those two being symbol aliasing, because a call inside a range two names
share is counted twice. The count above is a third population: distinct `BL` sites
that lie inside the bytes of at least one exported symbol, counted once per
address, by a standalone scan rather than by the report's harness. This page does
not subtract one from the other or present the difference as a discrepancy; what
all three support is the claim the step depends on, which is a share rather than a
count: most direct calls end in the indirect branch the step decodes.

**The tests.** Two that fail before the change and pass after it, and one on the
record. A decoder test: `arm64::decode(0xd61f0020, 0)` and
`arm64::decode(0xd63f0020, 0)` return a refusal before the change, and afterwards
return the `BR` and `BLR` variants carrying register 1. A translator test: a body
containing `blr x1` is refused before the change as an unsupported word, and
afterwards as an indirect call through a register the engine cannot resolve, with
`BLR` and the register named in the message. And a
report test on the new array: every record carries `(library, symbol, offset,
cause set)`, so that a set of blocked functions can be named from the JSON rather
than from a count.

## Step 3: what it is

**A PLT stub names its callee in memory, not in the instruction stream.** The
stub is four instructions: `adrp` puts a page in a register, `add` (or the `ldr`'s
own offset) names the slot in that page, `ldr` loads what the loader bound there,
and `br` goes through the register. Nothing in those four words says which
function they reach. The translator cannot read guest memory, so the map now
records what the loader wrote into a slot, and the translator resolves the branch
against that record before lowering starts.

**Three outcomes, and the difference between them is the point.** A slot recorded
with an address in it lowers as a call to that address: a rel32 to the body that
holds it when the target is inside the unit, exactly as a direct branch to the same
place would be, and a dispatched call through the runtime only when the target
leaves the body and a runtime is present. A slot recorded as zero, or not recorded at all, is
refused as `UnresolvedCallTarget { slot }`, naming the slot: a value a caller can
look up and report, not a panic and not a jump. A register holding something the
analysis cannot follow keeps the `IndirectCall { mnemonic, register, offset }`
refusal. The analysis clears every register fact on any instruction it does not
model, and the analysis runs per basic block: every block starts from nothing, so
a `br` that two paths reach is resolved only when the block that contains it
establishes the slot itself, and otherwise refused. A register is credited only
with a value its own block put there.

**The closure follows the slots it can resolve, and the seeding is bounded by
construction.** `call_closure` seeds a resolved target as a unit start only when
the map already holds that address, at most one per resolved slot, and the visited
set that terminates the direct walk terminates this one too. A body that does not
decode, or whose resolution refuses, seeds nothing.

**The loader records what it writes, and the census models what it would write.**
`plan_rela_table` marks a place as a GOT slot when the relocation is `GLOB_DAT` or
`JUMP_SLOT`, and `RawObject::write` records the slot and the value in the same
iteration that writes it, so the map never carries a second computation of the same
address. That path is the runtime's. The census cannot use it: every library in the
pinned corpus is refused by the loader before it writes anything, because they
carry `TLS_TPREL64`, which is M5's, so `scripts/blocker-report.py` derives the
slots from the relocation tables instead and `real_coverage` says so in its own
output on every run: a model of what the loader would write, not a load.

**The numbers, measured 2026-12-27 at `0313b87` on the pinned corpus.** The unit
offering, which is the instrument `docs/COVERAGE.md` records, reads **1,292 of
9,325 functions (13.9%)**, unchanged from the baseline. The code map reads **1,372
of 9,325 (14.7%)**. The code map with every derived slot removed reads **1,372 of
9,325 (14.7%)**: identical, cause table included. So the slots move nothing in this
census, and the 80-function difference between the map and the unit offering is the
map path rather than the slots. Both map figures come from

```sh
./target/release/examples/real_coverage \
  --manifest libc6.manifest --manifest zlib1g.manifest \
  --manifest libsqlite3-0.manifest --manifest libssl3t64.manifest \
  --manifest libstdc++6.manifest --map [--no-slots]
```

with the manifests written by `python3 scripts/blocker-report.py` from
`scripts/corpus.lock`.

**The slots the model derives, and what they are checked against.** libc.so.6 77
slots and 13 undefined functions; libz.so.1.3.1 55 and 19; libsqlite3.so.0.8.6
1,386 and 90; libssl.so.3 786 and 598; libstdc++.so.6.0.33 1,585 and 180. Slots
exceed imports everywhere, which is what a GOT holding data symbols as well as
functions looks like, and the counts track the objects' import counts, so the parse
reads real GOT slots rather than something else.

**Why the milestone's fourth criterion is measured and not met.** 977 functions
carry the indirect cause. Classified by the site of the first `BR`/`BLR` in the
body, all 977:

| count | what the site is | example |
| --- | --- | --- |
| 442 | a function pointer stored in data, reached by a second load off a slot | `libc.so.6:_IO_default_uflow+0x34` |
| 350 | the branch register comes from a computed value (mov/movz/add) | `libc.so.6:_IO_sgetn+0x3c` |
| 90 | no `BR`/`BLR` in the named body; the cause came from a callee the unit included | `libc.so.6:_IO_fread+0x0` |
| 54 | the `ldr`'s base has no producer inside the body | `libc.so.6:_IO_gets+0x2bc` |
| 25 | no write to the branch register inside the body | `libc.so.6:__call_tls_dtors+0x44` |
| 9 | the `ldr`'s base is a computed value | `libc.so.6:glob64+0x1808` |
| 4 | a load from an address that is not a relocation slot | `libc.so.6:__idna_from_dns_encoding+0x64` |
| 3 | the `ldr`'s base is not `adrp`+`add` | `libc.so.6:gethostbyname2+0x47c` |

**Zero sites are a slot resolved to a non-zero address that still refuses.** That
is what this census can see, and it is not the same as the pass being free of
defects: a census of refusals cannot see a resolution that succeeded with the
wrong address, which is the class the reviewer found by running the translator
against the interpreter rather than by counting refusals. The regression for that
is in the tree, and the pass is described above as it now behaves, per block,
rather than as it behaved when these counts were taken.

**Which rows are proved and which are bounded only.** The 442 is traced: the site
does `adrp` -> `ldr` (a slot holding a pointer to a data object) -> `ldr` from a
field of that object -> `br`/`blr`. The field's address is in no relocation table,
so nothing names it and no map can hold it; the refusal is correct by design. The
90 is proved in the weaker sense that the named body contains no `BR`/`BLR` at all,
so the cause belongs to a callee the unit included. The 350, 54, 25, 9, 4 and 3 are
**not a slot this pass can name**, which is not the same as unreachable by any
static analysis, and no row here should be read as the stronger claim.

**How those counts were produced.** By a scratch script run outside the tree, not
by a tested tool: it reads `blocker-report.json`, decodes each site and the writes
before it, and follows `ldr` -> `add` -> `adrp` to a slot address. It is recorded
here because the table would otherwise look like the output of the census, and it
is not. A permanent per-site classifier would enter the tree with its own tests.

**A limit worth stating next to the claims rather than after them.** An indirect
call whose target is loaded from data is outside what this translator resolves.
The value lives in guest memory the translator cannot read, and the design refuses
by name rather than guessing, because a guess here is a jump to an address nothing
vouched for. 442 of the 977 affected functions are that shape, and reaching them
would take resolving a guest-memory pointer at run time, which is a different
design and not a larger version of this one.

## Step 4: what it is

**The budget belongs to the chain, not to the entry.** Contract item 6. The step
budget used to live in the translated block's own frame and was set to the full
allowance on every entry, so a callee started a fresh allowance and a recursion
that returned but never ended could refresh its way past any bound. It now lives
in `GuestContext`, which is the one piece of state a call chain shares: the block
loads it on entry, the commit before a dispatched call hands the remainder to the
callee, the reload after it takes back what the callee left, and the epilogue
writes it out. The host boundary sets the allowance once, when it enters a chain,
and the C-ABI trampoline does the same.

**The boundary and the call are two different entries, and the first version of
this step conflated them.** `TranslationRuntime::call` is the host boundary: it
sets the allowance and then enters. A call from inside a chain goes to
`enter`, which does not touch the allowance, so a callee continues what its
caller had left. While both went through `call`, every dispatched callee reset the
budget to the full allowance and threw away the remainder the caller had handed
down, which is the one thing this step exists to prevent.

**That costs an ABI change.** `GuestContext` grew one field: `GUEST_CONTEXT_SIZE`
in the bridge goes from `GUEST_REGISTERS * 8 + 32` to `+ 40`, and the trampoline
initialises that word rather than leaving a zero budget that would trip on the
first block. `TRANSLATOR_CACHE_VERSION` is 17.

**Two bounds, proved.** In `crates/translation-core/tests/chain_budget.rs`, each
case on a thread with a deadline so a regression fails instead of hanging:

- a chain that never returns inside one body trips the budget it was entered
  with. The body is `bl` to its own start with the return address inside it, so
  the call is legal and the chain simply never ends; it finishes on
  `STEP_BUDGET_FAULT`. This covers the in-body branch path only.
- a dispatched call spends the caller's allowance. Two callees that differ by ten
  instructions differ by ten in `context.steps`, and twenty extra instructions in
  the caller cost twenty: 999,986 at the base case, 999,976 and 999,966. The
  assertion is on the context rather than on a full exhaustion, because
  exhausting a chain through the dispatcher used to reach the host stack before
  the budget; #188 removed that, and the assertion stays on the context because it
  is the budget this case is about. On the head before the boundary and the call were separated, the
  same test reads 999,988 for a ten-instruction callee, 999,978 for a
  twenty-instruction one, and 999,988 again when the *caller* is twenty
  instructions longer: the callee's length still cost its own instructions,
  because the callee reset the budget and charged itself, and the caller's length
  cost nothing at all, because the reset threw the caller's spending away. That
  second half is the defect in one line.
- the stack guard is the other bound. The body is `stp x29, x30, [sp, #-16]!`
  then the same `bl`, on a 4 KiB guest stack, so `SP` walks out of mapped memory
  in a few hundred entries: it finishes on a guest memory fault, not on the
  budget, which is the identity criterion 5 asks for.

**The third criterion did not hold, and the record is the measurement rather than
a claim.** A chain of nested guest calls, run on a thread with a 128 KiB stack,
passes at 100 levels and aborts with a host stack overflow at 200. Measured at
`2553c23` with

```sh
cargo test -p translation-core --test chain_budget
```

on a body of `stp x29, x30, [sp, #-16]!; bl next; ldp x29, x30, [sp], #16; ret`
repeated once per level. That is between 655 and 1310 bytes of host stack per
guest call, and at the default 8 MiB thread stack it puts the crash somewhere
between 6,000 and 12,000 levels.

The cause is visible in the lowering: a dispatched call is `call rax` into
`dispatch_call`, which translates the callee and enters it, so each guest level is
a host frame. Contract item 6 says the opposite — a call is a jump inside the same
host frame — so the code is out of conformance with the contract rather than the
contract being wrong. Making it a jump needs a dispatcher loop that keeps one host
frame per chain and re-enters a caller at a guest return address; the unit path
already does that statically for a fixed set of bodies, and the on-demand path has
no equivalent, so it is a design of its own rather than a change inside step 4.

Criterion 3 moved to its own issue, #188, with the numbers above and the failing
deep-chain test as its acceptance criterion. **It has since landed.** A block
returns the guest address the chain continues at instead of calling the next
block, and the dispatcher loop enters it in the frame it already has, so the chain
above is bounded in host stack as well: the same 200-level body that aborted on a
128 KiB thread stack now finishes on it. The record of that change, including the
cost it pays and the requirement it puts on a code map, is in #192 and in contract
item 6 above. What this step claimed at the time — guest steps and guest stack, not
host stack — was true of the tree it was measured on.

## Step 5: what it is

**It is a fixture, and it found a defect rather than confirming one.** The fixture
is a PLT-shaped body: `adrp` puts a page in `X16`, `add` names the slot, `ldr`
loads what the loader bound there, `br` goes through the register it loaded. The
body never names the callee. The only thing that says where the call goes is the
slot, and that binding exists twice on purpose - in guest memory for the
interpreter, in the code map for the translator - so a disagreement between the
two records fails the comparison instead of being papered over. It joins
`compare_every_fixture_case`, so it is compared by the suite's own code on every
pull request, in both epilogue shapes, and the comparison is the suite's: the
return value, all of `X0..=X30`, `SP`, `NZCV` and the final memory image.

**What it caught is a caller's register file erased by a callee.** On the head
before this step, three cases, three failures, all `final guest state differs`, and
the same two registers every time: the interpreter ended with `X16 = 0x3018` and
`X17 = 0x1010`, the page and the slot value the stub had loaded, and the translator
ended with both zero. The return value, `X0..=X3`, `SP` and `NZCV` all matched, so
the indirect call itself worked. The block entry zeroed `X6..=X30` instead of
loading them from the context, which is invisible while a body runs alone and wrong
the moment one body dispatches another: the callee's write-back then erases the
caller's registers. The commit before a dispatched call already put them in the
context, and nothing read them back out. The entry now loads `X6..=X30` from the
context; a host entry whose context holds zeros still gets zeros. That changes the
emitted x86_64, so `TRANSLATOR_CACHE_VERSION` is 18.

**The shape is the shape the path has now, and the shape it does not have is
recorded rather than assumed.** The branch is `BR` and not `BLR`: the callee's
result is the body's result, so nothing comes back to the stub. A call that comes
back needs the callee to return into the caller's continuation, and a dispatched
callee's `RET` names an address the block it was lowered in cannot resolve, so it
faults with the branch-target fault, `1`. That was measured while building the
fixture - cached addresses `0x1000` and the callee, the continuation never entered -
and it was the shape #188 was about, so this fixture does not pin it. #188 landed
the dispatcher loop, and the returning shape is now a fixture of its own beside
this one. Two other
constraints came out of the same measurements: the `adrp`/`add`/`ldr`/`br` run has
nothing between the load and the branch, because slot resolution is per basic block
and clears what it knows at every instruction it does not model (a `MOV` between
them is refused as an indirect call naming `X17` at offset 20); and the callee sits
inside the image, because the interpreter refuses a register target outside the
image it was given.

**The interpreter needed nothing for this shape, and needs one thing for the next.**
Its unit model executes the `BR` through the slot the fixture exercises, with the
branch target resolved against the image. A return from a call made through a
register is a different matter: `unit_return_addresses` is built from `BranchLink`
alone, so a `BLR`'s return address is not in it and the `RET` is refused as an
invalid branch target. That was fixed and then reverted: no fixture can exercise it
while the translator cannot return from a dispatched callee, and an unexercised
change is not coverage. It belongs with the change that makes the returning call
work, which is #188's.

**Measured on the step-5 branch with `cargo test -p translation-core --test
differential`:** three case failures on the head before the entry fix, all `final
guest state differs`, all of them `X16` and `X17`, read at `0b61008`; six tests
passing after it, three of them the new cases, in both epilogue shapes, read at
`fd167af`, which changes the fixture's comments and no word of it. No corpus
run: nothing in this step is measured on the corpus, and the corpus rows are step
7's.

**What this step does not do.** It adds no lowering - the slot path is step 3's and
this measures it. It does not adjudicate the fixture on qemu, which is step 6's,
though the fixture is the natural input for it. It does not make a call that
returns work, which is #188's.

## Steps, each with something measurable

The contract's items cover the milestone, not any one step, so each row below is
read against what that step can actually reach, in both directions. A refusal or a
mechanism belongs to the step where its input first exists, so a row that claims
more than its step can produce is a row that can be satisfied on paper and not in
the tree. And a row that claims something an earlier step already produces is a row
that is satisfied before its own step begins: row 5's measure named the two-body
fixture, which step 2 lands with the map and the return rule, and it now names only
the register-reached fixture its own step can be the first to exercise.

| step | work | measure |
| --- | --- | --- |
| 1 | decode `BR` and `BLR`; keep them refused by the translator until step 3 | the `BR`/`BLR` row leaves the decoder bucket and appears as a translator row; the two mnemonics are decoded, and the corpus holds 33 distinct encodings of them, 8 `BR` and 25 `BLR`, counted by the command in step 1. No cache version is bumped here: `TRANSLATOR_CACHE_VERSION` is for a lowering change, and this step adds no lowering |
| 2 | code map; on-demand translation cached by address; direct call lowering; a direct branch to another function's entry; the return rule; and the outside-image refusal at translation time, `CallTargetOutsideImage { target }`. The chain budget is step 4's, not this step's: the contract's item 6 is what makes a recursive chain terminate, so this step's fixtures are non-recursive | corpus functions lowered at one head, measured twice: the unit offering as the control and the code map as this step's own reading, published as a pair with that head and the command. A pair is two totals, and the instrument sorts every function into three buckets rather than two: lowered, a blocked record, and a disagreement, where the verdict accepts the body while the word scan still finds a blocker inside it. The third bucket is in neither column, so neither the pair nor a set difference over the blocked record can say on its own whether a function lost its lowering; all three are recorded at step 7. The two-body fixture passes against both backends, which is a direct call reaching a callee outside its own body |
| 3 | indirect call through a resolved GOT slot; refusal for an unresolved one; and the runtime half of the outside-image refusal, naming the address when it is first known only then, because an indirect call's target is a register's value and cannot be known when the body is translated | the functions blocked on `BR`/`BLR` at `247ec72`, named and re-identified from the per-function record step 1 adds, lowered after. **The record is step 1's, not this step's:** it lands with the decode, because the row stops being a decoder row the moment the words are accepted and the functions can no longer be re-identified, and this step is where the record is used |
| 4 | the shared budget, with the stack guard as the only other bound | a self-call terminates through the budget or a stack-write fault, never by exhausting the host stack, bounded externally by the test so a regression fails instead of hanging |
| 5 | interpreter parity for all of the above, the decoded indirect branch included | the differential suite's existing fixtures still pass; and a fixture that reaches a callee through a register passes against both backends, which is the parity ground rule 1 requires for the words step 1 decoded. That fixture is this step's, not step 1's: step 1 refuses the words and cannot exercise them, and the two-body fixture the direct call needs is step 2's, where the map and the return rule land |
| 6 | the qemu check: a callee reached directly and through a GOT slot | `scripts/oracle-harness.py` passes on the new fixture, with the same final state on both sides |
| 7 | re-measure and record | `docs/COVERAGE.md` updated with the new table, date, commit and **the same corpus digests**, read from `scripts/corpus.lock` rather than the live index. The condition this row used to depend on is met at `ac587fc`: `scripts/blocker-report.py` keys the extraction root by the verified digest, writes a marker carrying the size and the sha256 it verified, and refuses a root that has no such marker, so a lock entry cannot label stale bytes with its own version. **The reading this step records is the code-map instrument's own**, taken here with its own commit and added as a third row beside the two the page already carries: it does not replace the 1,292 and the 3,326, which are taken with the unit offering, and step 2's pair is taken at one head, the unit offering as the control and the code map as that step's own reading, so that the two are comparable. **The record carries four things this row is judged on:** the step-2 pair with its head and the command; the blocked record and the disagreement list beside it, because a function whose verdict accepts the body while its word scan finds a blocker is in neither column, and a set difference over the blocked record alone would report no loss while the total had moved; the comparison across the two, so a function that lost its lowering is named rather than netted out of a total; and the attribution counts for both instruments, because a pair of totals with a partly unattributed record does not say why either number is what it is |

**The arithmetic in rows 2 and 3 is a count, not a projection.** 1,292 lowered and
3,326 blocked are disjoint by construction, and the three sole columns are disjoint
from each other because a sole function carries exactly one cause, so the sum is a
sound count of functions. It becomes a prediction of what a mechanism lands only
under five conditions, stated here because a projection labelled with only some of
them is a number that will be quoted without them:

1. **The terms are disjoint and the sum is exhaustive of them.** This holds by
   construction, which is why the count is sound; the functions carrying two or
   three call causes at once are outside the sum, which is why the sum is not an
   estimate of them.
2. **Removal per cause.** Fixing a cause lowers every function whose only cause it
   is. The sentence "nothing else stands in their way" is this condition stated as
   prose, and it is a claim about the mechanism's coverage cause by cause.
3. **Translation is on-demand, so a caller is judged on its own body.** Under an
   eager closure a caller inherits its callee's refusal, and a function whose only
   cause is a direct call is then refused for a reason that belongs to its callee.
   That is what the map path's first measurement showed: it came in below the
   control, 1,259 against 1,292, and no library gained. Both numbers are at
   `ec42e8d`, the eager head, which is not an ancestor of the branch this page
   lives on: that branch is kept as the record of why the design changed, so the
   numbers stay checkable there. The step-2 head is where the on-demand design is
   measured and its pair is recorded at step 7; the eager head stays named here
   because it is the reason the property is written down at all. Additivity in this
   table is a design property of the mechanism, not arithmetic.

   **A unit that carries more than the entry body does not change this**, and the
   distinction is the fallback rather than the closure. The on-demand unit now
   carries the bodies the entry calls and returns into, bounded, so a chain that
   stays in the image runs in one frame; but it is attempted, not imposed. If any
   body in it refuses, the unit is the entry body alone and the calls dispatch,
   which is what the eager head at `ec42e8d` could not do and why it lost 33
   functions. So a caller still lowers exactly when it lowered, the census verdict
   is unchanged by construction, and the closure is paid for only where it
   translates whole. The measurement that keeps this honest is the census itself:
   every function's verdict is the runtime's `translates` question, so a change to
   the unit that moves the verdict count is visible in the same number this page
   is about.
4. **The attribution is complete for the function's own body, and it is not.** The
   walk stops at a word the decoder refuses, so a blocker after that word is
   invisible. Step 1 is where that became visible: once the walk continued past
   `BR` and `BLR`, 21 functions stopped being sole causes. An empty cause set is
   the record saying "blocked, and no single word in this function explains it",
   and it is not a small corner. In the control run exactly two functions carry
   one, `libc.so.6:cnd_init` and `libc.so.6:wcscspn`. At the eager map head there
   are 35: those two plus the 33 the code map refuses and the control lowers, and
   33 of the 35 are functions the control lowered. So an empty cause set is where a
   mechanism's inheritance shows up. A page that reads the sole columns as the whole
   story does not see them, and "nothing else stands in their way" stays a claim
   about the instrument rather than about the corpus. Both counts and the
   per-function record behind them are the writer's measurement, in the record
   `blocker-report.json` carries. With the corrected check the record still carries
   unattributed rows in both instruments, 1,041 in the control and 649 in the map
   path, so the attribution is not complete there either. Those two counts are
   measured with the check that landed as `51d1ebc`, an ancestor of this branch and
   not its tip, on the same pinned corpus as the pair; that commit's own message
   reports larger counts on a rebuilt 9,555-function corpus, which is a different
   corpus and not the one used here. The earlier figure of 20 came from a check that
   ignored the symbol name, and a check that does not read the name is not measuring
   attribution.
5. **The mechanism removes the cause and adds none.** 1,259 against 1,292 is a
   measured violation: 33 functions that lowered under the unit offering stop
   lowering under the code map. The sharper form is what makes it invisible: the
   mechanism takes functions out of the first term of the projection, the 1,292
   that lower today, and those 1,292 are exactly the population the 33 came from.
   It moves them into the blocked count without giving them a cause at all, which
   is why no sole column records them, and a sum of removals cannot express it. The
   step-2 head `7e8a4bf`, not an ancestor of this branch, came in above its control
   rather than below it, on the pinned corpus - the five libraries in
   `scripts/corpus.lock`, Debian trixie arm64, 9,325 functions - which is the design
   change doing what it was changed to do; that is a statement about a total and not
   about monotonicity. A total above the control is compatible with the same functions
   still being lost. What answers it is the record at that head with all three of the
   instrument's buckets in it, and the answer there is that nothing which lowered under
   the control stopped lowering under the map: the movement runs the other way, with the
   disagreements counted where they are. Step 7 carries the counts.

Two more are easy to miss and cheap to hold: "lowered" has to mean the same
predicate at both ends, and both readings have to come from one instrument at one
commit. The second is why the row above asks for a pair rather than a before and
after: at one head there is a control and a step reading, and a reader who sees
"before and after" goes looking for a second commit that does not exist.

So 4,337 and 4,618 are targets only under those five, and a reader who takes them
as predictions is reading them as the page does not intend. The measurement that
settles them is the pair, with the functions that moved named rather than counted.

## Output

- A pair table: each call cause, the control's count and the step's own reading at
  one head, and the running share of the corpus.
- `docs/COVERAGE.md` updated in place, with the new ranking showing what is left.
- Machine-readable: the same `blocker-report.json` from the same command, whose
  schema gains one new array — a per-function record, so a set of blocked
  functions can be named and re-measured — plus the differential fixture record
  for the two-body case. No second report file and no second command.
- The corpus digests pinned in `scripts/corpus.lock` (added by the corpus-pinning work),
  so the numbers in step 7 can state the same hashes as the numbers in step 0.

## Done when

The answer, not only the tooling:

1. **The share is measured against a number fixed before the work starts:
   at least 50.0% of the corpus, 4,663 of 9,325 functions, must lower.** That is
   the pass condition, and it is chosen now rather than after the measurement.
   - **Below 50.0%: does not pass.** That is a legitimate outcome of a
     measurement: it means the analysis or the implementation is wrong, not that
     the corpus was unlucky. The response is to publish the number, diagnose
     which of the two it was, and say so in the PR, never to adjust the corpus,
     the criterion or the corpus's function count after the fact.
   - **50.0% to 62.3%: passes**, and the shortfall against the 5,814
     three-causes figure is recorded as a finding: it means some of the
     multi-cause functions did not fully unblock. The sole-cause path lands at
     4,618, which is below this band and 45 short of the floor, so a result here
     means some multi-cause functions unblocked, and the page says before the
     work starts that the sole-cause path alone does not reach the floor.
   - **Above 62.3%: passes**, and is a finding about the analysis in the other
     direction: some functions the report counted as blocked on something else
     were in fact blocked on a call, so the ranking in `docs/COVERAGE.md` is
     wrong in a way worth correcting before the next milestone is chosen. It is
     not a reason to raise the pass number for this milestone.
2. **At least one function reaches an imported symbol through a PLT stub and
   returns the right value under `qemu-aarch64-static`**, with the callee entered
   both directly and through the resolved GOT slot.
3. A call to an address outside the loaded image is refused by name, with a test
   per refusal variant.
4. A self-call terminates through the shared budget or the stack guard rather
   than the host, with a test that bounds it externally so a regression fails
   instead of hanging.
5. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -D
   warnings`, `cargo test --workspace` and `cargo bench --no-run` pass;
   `TRANSLATOR_CACHE_VERSION` is bumped; the refusal list is still exhaustive;
   and `docs/NATIVE_BRIDGE_CONTRACT.md` gains the line that `CONTRIBUTING.md`
   requires for a change to the ABI contract or its limits.
6. A PR states which numbers were measured, on which corpus, at which commit, and
   which of them are predictions that did not come true.
7. **No regression below the floor.** The 1,292 functions that lower at
   `247ec72` still lower after the change. A mechanism that works and loses functions it used to translate is a
   failure, not a trade-off, and the comparison is function by function rather
   than on the total.

## Limits, stated next to the claims

- **A call that returns does not mean the callee is correct.** The differential
  fixture checks one callee against the interpreter and qemu. The corpus number
  says functions lower; it does not say they compute the right thing, and it does
  not say they run: imports, TLS and the syscall surface can still stop a
  function at run time.
- **A mechanism can add a cause, so a sum of removals is not a floor.** It was
  measured at the eager head `ec42e8d`, not an ancestor of this branch: functions
  that lower under the unit offering stop lowering under the code map, and no library
  gained. The later head's total came out above its own control, which shows the
  design change moved the total and does not show that nothing was lost; the record at
  step 7, with the instrument's three buckets in it, is what answers that. The
  conditions under which the arithmetic in rows 2 and 3 becomes a projection are stated
  with the steps table, and monotonicity is the one measured false rather than argued.
- **Recursion is bounded, not proven.** A recursive fixture must terminate and
  agree with the interpreter; nothing here claims anything about deep recursion,
  stack growth, or a callee that never returns.
- **The 62.3% figure assumes every call cause is fixed at once.** If step 2
  lands and step 3 does not, the honest number to quote is the one measured, and
  the band that matters is the one below it.
- **Tail calls are resolved, not re-verified.** A `B` outside the body enters the
  target block; that the target's own behaviour is right is the callee's problem,
  the same way a `BL` is.
- **Before `d9ef3af`, a refusal named the wrong address.** Block discovery
  reported a branch target as the instruction's offset inside the body plus the
  displacement, which is the guest address only when the body starts at zero. A
  refusal read from a run before that commit names a value off by the function's
  entry address; the refusal was right, the number printed in it was not.
- **Lazy PLT binding is out of scope.** Only GOT entries the loader has already
  written are followed; a zero slot is refused by name.
- **This is not an ABI implementation.** The call contract covers moving control
  to the right address with the right `LR` and back again. Argument passing
  beyond the subset the engine already handles, variadic conventions, and calls
  into a second object that has not been loaded are separate questions this
  milestone does not answer.
