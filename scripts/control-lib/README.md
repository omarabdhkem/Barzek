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
