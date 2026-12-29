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
API needs a token this environment does not hold. So the reason for the failure
is **not recorded anywhere**, and nothing here should be read as a diagnosis.

## What to do next

1. With a token: `GET /repos/omarabdhkem/Barzek/actions/runs/52510653396/jobs`
   for each step's conclusion, then
   `GET /repos/omarabdhkem/Barzek/actions/jobs/162455296438/logs` for the text.
   The run-level `/actions/runs/52510653396/logs` returns a zip if the job log is
   empty.
2. Fix what the log names. A freestanding aarch64 `_start` with no libc has no
   `__stack_chk_fail` and no `memcpy`, and clang emits calls to both unless told
   not to, so `-ffreestanding -fno-builtin -fno-stack-protector -nostdlib` is a
   candidate - **a guess, not a finding**, and it must not be applied before the
   log is read.
3. Put the job back with the same pinned qemu archive digest the differential job
   uses, and confirm it fails for a reason the next person can read.
