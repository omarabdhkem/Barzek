# The repair plan: seven steps, what closed, and what did not

**The plan is the owner's.** His design note sets the order the engine's foundations are
repaired in: seven steps, each with the test it must pass, taken in the order written
rather than in the order that looks cheapest. The middle column below is his own test line
for each step, translated from the note.

**State on 29 December 2026: all seven steps are merged on `main`.** Head `98136c2`, and
the five checks on that head are green. The sequence is closed as work. One leg of step 7's
own test is not closed, and it is not a code question: it is the first item under
[What is not closed](#what-is-not-closed).

## The seven steps

| step | what it is | the test it names | merge | PR |
| --- | --- | --- | --- | --- |
| 1 | the loader moves into the engine, and `barzek-run` is the way in | `add 20 22` prints `42` | `fbbb903` | #297 |
| 2 | the guest enters on its own stack pointer, on both backends | a function saves a number on the stack and returns it | `fbbb903` | #297 |
| 3 | each library is loaded into its own reserved guest range | two libraries at once, each reading its own constant | `21b6157` | #298 |
| 4 | the translated code reads the library's address at run time | the same cache at two addresses, each load seeing its own | `f43e2d7` | #299 |
| 5 | an error separate from the result in the engine's interface | a wrong read returns an error, not a number | `dfa9036` | #301 |
| 6 | the code map on the path the runtime actually takes | a function calls another function | `512dca5`, `2a11c63` | #303, #304 |
| 7 | a real `adler32`, from zlib | the result matches QEMU | `6c922a5` | #305 |

Steps 1 and 2 are one merge, on the branch `repair-step-1-2`. Step 6 took two: the map on
the runtime path, then the generated stub that dispatches through it, because the first
proved the path and the second is what `getTrampoline` serves. Where a step's landed test
is not exactly the line above, the PR named beside it and the step's own notes say what
landed; step 7's difference is the one that matters and it is stated in full below.

Three merges came out of the same work and are not steps, named here so that a reader
diffing `main` does not have to guess what they are:

- `860ada2` (#300): the far-delta scratch is never the destination, found while testing the
  rewrite step 4 makes.
- `ca0cc83` (#302): a guest fault is a sentence again, not a panic. Step 5 made the engine
  return an error, and the CLI's own fault path still panicked on it.
- `98136c2` (#306): [`STEP-7-NOTES.md`](./STEP-7-NOTES.md), which records the qemu leg
  below.

## Step 7: what it proved, and against what

The test is `crates/translation-core/tests/zlib_adler32.rs`. It runs `adler32_z` - 1,476
bytes cut unaltered from Debian's arm64 build of zlib 1.2.13, symbol at vaddr `0x2700`, the
cut's sha256 `eafd4149a111b33f3cb98b8b25014e1acc00c72c337ab3a668644ca1f78b4468` - through the
engine and compares the result with zlib's own answers on four inputs:

| input | zlib's answer |
| --- | --- |
| empty | `0x1` |
| `a` | `0x620062` |
| `hello world` | `0x1a0b045d` |
| 6,000 bytes of `x` | `0x1da4fd17` |

The last one is past zlib's 5,552-byte `NMAX` block, so the loop's carry path runs rather
than only the straight line.

**Against what, exactly.** The four expected values come from zlib's C implementation, not
from this project: the test compares the engine with an outside implementation, which is
what makes it evidence rather than a comparison with itself. The function decodes
completely - 369 of 369 words, no SIMD, no `BL`, no `BLR` - which is why a map holding only
those bytes is enough to run it. Provenance, the extraction command, the licence and the
command that produced each expected value are beside the fixture, in
`crates/translation-core/tests/fixtures/zlib/README.md`.

**What step 7's own line asks for and this does not do yet.** The line names QEMU. What
landed compares the engine with zlib's answers inside the process. The leg that would run
the same bytes under `qemu-aarch64` is the first item below, so the step's acceptance rests
on an outside implementation's answers and not yet on a second execution environment.

## What is not closed

**1. The QEMU leg of step 7's test, reproduced but not yet run.** A `zlib-oracle` job was
written and failed in CI three seconds into the step "Build the aarch64 caller around zlib's
own code" (run `52510653396`, job `162455296438`). The job was taken back out in `d9942bb`
rather than shipped red, and its log could not be read: the Actions log pane rendered no log
nodes and no annotation text, the web paths for a job log answered 404, and the REST API
needs a token this environment does not hold.

**The failure was then reproduced without the log.** The job's own two commands, run on
29 December 2026 with a clang driver at the job's flags, fail at the link:

```text
ld.lld: error: undefined symbol: memset
>>> referenced by adler32_caller.c:169 (/tmp/adler32_caller.c:169)
>>>               adler32_caller.o:(_start)
```

Line 169 is the loop that fills a 6,000-byte static buffer with `x`. The compiler lowers
that fill to a `memset` call, and `-nostdlib` gives it no `memset` to link against. Adding
`-fno-builtin` - with `-ffreestanding`, and `-fno-stack-protector` against a distro default
that needs libc - links: a static aarch64 ELF, 6,072 bytes. That is a build result and not a
run: this environment has no `qemu-aarch64`, so the four answers and their comparison are
still the job's to produce. The job is back in `.github/workflows/rust-ci.yml` with those
flags, and its own run is the evidence: green means qemu ran zlib's bytes and the four
answers matched, and red now fails at a step a log can be read for.

**2. One sentence in `README.md` still describes step 4 as outstanding.** It was last
touched at `b180b20` (#298, step 3), and it says the translated code for a function still
carries the address it was compiled at. Step 4 is what made that code read the address at
run time, so the sentence is false on this head. It is a documentation defect and nothing
depends on it; the rule here is to narrow a limitation rather than delete it, and the
replacement sentence is not written yet.

## Where the numbers live

This page records the sequence, not the measurements. The scoreboard - the current value of
every number the project quotes, with the commit and the tool that produced it - is
[`SCOREBOARD.md`](./SCOREBOARD.md). Issue #87 held it until 26 December 2026 and is closed;
its body is kept as the record of what happened rather than edited. The per-step working
notes are [`STEP-4-NOTES.md`](./STEP-4-NOTES.md) and [`STEP-7-NOTES.md`](./STEP-7-NOTES.md).
