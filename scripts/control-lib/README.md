# The M6b control library

**What it is for:** this is the object that proves the run path can execute something the engine did not translate, so that a corpus share measured against it is measuring translation and not the harness.

A control for the run-share harness has to be the same shape as the thing the
harness measures: an object, loaded by the engine, entered by symbol. Five
bodies in a test file are not a control, because the body path passes them
before any loaded-object work exists. `docs/ROADMAP.md` says why.

| file | what it is |
| --- | --- |
| `control.c` | the five exports, freestanding, no libc, no TLS, no ifunc |
| `build-control-lib.sh` | builds `control.so` and asserts the properties rather than claiming them |
| `control.so` | the built object, checked in so a run needs no compiler |
| `control.so.sha256` | the digest the harness reports and the corpus report publishes |

The five exports and the shapes they cover:

- `control_sum_six` - an add chain over six arguments, so the arguments arrive in
  `w0..w5` and the result leaves in `w0`
- `control_nested_call` - a call that stays inside the object, so the path is
  taken without going through the PLT
- `control_memory_copy` - a byte loop over a 32-byte stack buffer
- `control_bit_branches` - branches on single bits, including the all-zero case
- `control_condition_matrix` - a comparison chain in both signed and unsigned form

Every function is pure in its arguments. Nothing has to be set up before it is
entered, so the same inputs go to the translator and to `qemu-aarch64` and the
two states are comparable.

## Building

```
scripts/control-lib/build-control-lib.sh
```

The script exits 3 with a named reason when `clang`, `ld.lld` or `readelf` is
missing: a build that cannot check the object must not produce one that looks
checked. When the tools are present it fails on any `DT_NEEDED`, any TLS
relocation, any relocation type outside `RELATIVE`, `ABS64`, `GLOB_DAT` and
`JUMP_SLOT`, and any of the five exports missing from the dynamic symbol table.
It writes `control.so` and `control.so.sha256` beside itself.

## Why this path

`docs/ROADMAP.md` names the source as
`crates/translation-core/tests/fixtures/control-lib/control.c`. That path is
inside `crates/`, which the slice's authorisation leaves to the writer, so the
control lives here under `scripts/` instead. The object is the same object and
the assertions are the same assertions; only the directory differs, and the
roadmap's line should be updated to point here when someone with `crates/` write
access touches it next.

## Running it under qemu, and proving the comparison can fail

The control is not only built; it is entered and its results are compared, so that the harness that will load it is not the first thing to do so.

```
# qemu, pinned by hash and not by URL
curl -LO http://ftp.debian.org/debian/pool/main/q/qemu/qemu-user-static_7.2+dfsg-7+deb12u18+b3_amd64.deb
# sha256 c3e3ba2bd87f8c5b9a5da5ef21b5a3b82d7c63b89dd448d9ddaa4eabc5b6e402
dpkg -x qemu-user-static_7.2+dfsg-7+deb12u18+b3_amd64.deb /tmp/qemu
/tmp/qemu/usr/bin/qemu-aarch64-static --version   # 7.2.22
```

A static aarch64 image with a `_start` that calls all five exports and exits with `(a ^ b ^ c ^ d ^ e) & 0xff` is run under that qemu, and the same five functions are computed on the host from the C. What is held fixed is the image bytes, the arguments, and the compared value, which is the exit status; nothing is set up before entry, because the functions are pure in their arguments.

| run | arguments | qemu exit | host |
| --- | --- | --- | --- |
| control_sum_six(1,2,3,4,5,6) | the five exports, fixed | 246 | 246 |
| control_sum_six(1,2,3,4,5,9) | one argument moved | 242 | 242 |

The second row is the negative control, and the first attempt at it is worth keeping. Changing the last argument from 6 to 7 left both sides at 246, because `control_sum_six(1,2,3,4,5,7)` is 28 exactly as `(1,2,3,4,5,6)` is - the `(a ^ f) & 7` term gives back what the sum gains. A mutation that cannot move the observed value is not a control, however green it looks. With 9 the sides separate, so the comparison is observed both agreeing and disagreeing.

### The exit status is a lossy channel, by design

An 8-bit exit status is a fold, not a comparison of values. It proves agreement on the reduced value and nothing more. Collisions in it exist by construction: `control_sum_six(1,2,3,4,5,6)` and `control_sum_six(1,2,3,4,5,7)` are both 28, because the `(a ^ f) & 7` term gains exactly what the sum gains when the last argument moves by one, so those two arguments are indistinguishable through the exit status and no amount of care in the harness changes that. A collision is therefore not evidence of a bug, and a difference is not proof of correctness.

A sharper oracle exists and is deliberately not built here: the same image can write all five returns to a file and the comparison becomes the whole values rather than their fold. That is a change to the oracle, not a patch to this record.

This settles the oracle's half of the milestone criterion and not the criterion: the harness with `--oracle` against the engine's run path is what settles it.
