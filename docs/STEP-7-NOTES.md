# Step 7 notes: zlib's adler32, and the qemu leg that is not in the tree

## What landed

`crates/translation-core/tests/zlib_adler32.rs` runs zlib's own `adler32_z` -
1476 bytes cut unaltered from Debian's arm64 build of zlib 1.2.13 - and compares
the result with zlib's own answers on four inputs, the last of them past the
5552-byte `NMAX` block so the loop's carry path runs. Provenance, the extraction
command, the expected values and zlib's licence are in
`crates/translation-core/tests/fixtures/zlib/README.md`, beside the fixture.

The function decodes completely (369 of 369 words, no SIMD, no `BL`, no `BLR`),
which is why a map holding only those bytes is enough to run it.

## The qemu leg, attempted and removed

The plan's step 7 asks for the same function checked under qemu. Two scripts for
that are in the tree and exercised locally:

- `scripts/zlib-oracle-caller.py` generates a freestanding aarch64 caller that
  embeds the fixture bytes unaltered in `.text` and calls them, so qemu executes
  zlib's code rather than a re-implementation of it;
- `scripts/zlib-oracle-check.py` compares the four results with the same
  constants the Rust test pins, written as literals there so a drift has to fail.

A `zlib-oracle` job was added to `.github/workflows/rust-ci.yml` on branch
`step7-zlib-adler32` and **failed in CI**, three seconds into the step "Build the
aarch64 caller around zlib's own code" (run `52510653396`, job `162455296438`).
The job was taken back out in commit `d9942bb` rather than shipped red.

The failure could not be read. The Actions log pane is a virtualised viewer that
rendered no log nodes, no `pre` elements and no annotation text; the web paths
for a job log (`/actions/jobs/<id>/log`, `/actions/runs/<run>/job/<job>/log`,
`/actions/runs/<run>/logs`) all answer 404 to the browser session, and the REST
API needs a token this environment does not hold. So CI's own record of the
failure is **not recorded anywhere**, and nothing below the next section should
be read as a diagnosis.

## Reproduced outside CI, 29 December 2026

The job's own two commands, run at the job's flags, fail at the link and say why:

```text
$ python3 scripts/zlib-oracle-caller.py \
    crates/translation-core/tests/fixtures/zlib/adler32_z.aarch64.bin /tmp/adler32_caller.c
wrote /tmp/adler32_caller.c with 1476 bytes of zlib code embedded

$ clang --target=aarch64-linux-gnu -static -nostdlib -O1 -fuse-ld=lld \
    -o /tmp/adler32_caller /tmp/adler32_caller.c
ld.lld: error: undefined symbol: memset
>>> referenced by adler32_caller.c:169 (/tmp/adler32_caller.c:169)
>>>               adler32_caller.o:(_start)
```

Line 169 of the generated caller is the loop that fills its 6,000-byte static
buffer with `x`. The compiler lowers that fill to a `memset` call, and
`-nostdlib` gives the link no `memset` to resolve it against. Adding
`-ffreestanding -fno-builtin -fno-stack-protector` links, and produces a static
aarch64 ELF of 6,072 bytes; `-fno-builtin` alone is enough for this failure.

**What this does and does not establish.** It is the same two commands and the
same C file, but the compiler here is a clang driver this environment has, not
the Ubuntu `clang` package the runner installs, so the CI job could still fail
differently - the reproduction is of the mechanism, not of that runner's exact
output. And it is a build result, not a run: there is no `qemu-aarch64` in this
environment, so the four answers and their comparison are still the job's to
produce.

## What to do next

1. The job is back in `.github/workflows/rust-ci.yml` with the link fixed as above
   - `-ffreestanding -fno-builtin -fno-stack-protector` on the compile line - and
   with the same pinned qemu archive digest the differential job uses. Its own run
   is the evidence: a green job means qemu ran zlib's bytes and the four answers
   matched, and a red one fails for a reason a log can be read for, because the
   build step is no longer the step that fails first.
2. With a token, and only to confirm this record against CI's own text:
   `GET /repos/omarabdhkem/Barzek/actions/runs/52510653396/jobs` for each step's
   conclusion, then
   `GET /repos/omarabdhkem/Barzek/actions/jobs/162455296438/logs` for the text.
   The run-level `/actions/runs/52510653396/logs` returns a zip if the job log is
   empty. Nothing is blocked on this now that the failure reproduces here.
