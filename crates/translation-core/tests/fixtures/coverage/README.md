# Decoder coverage fixture

`coverage_fixture.aarch64.so` is a committed binary so the coverage number is
measured over one fixed file instead of whatever happens to be installed.

- Source: `coverage_fixture.c`, six small integer functions.
- Built with: `clang --target=aarch64-linux-gnu -shared -fPIC -nostdlib -O1`
- Size: about 1.5 KiB, ELF64 aarch64 shared object.
- Measured by `python3 scripts/check-coverage.py`, which runs
  `cargo run -p translation-core --example coverage -- <fixture> --all` and
  compares the decoded count against `scripts/coverage-baseline.txt`.
- Current measurement: 30 of 30 words decoded, counted over the executable
  sections of this one file, whose sha256 is pinned in the baseline file. Every
  word in this fixture now decodes. That says the fixture is complete, not that
  the engine decodes AArch64: it holds six small integer functions, and the
  classes it never exercises (SIMD, system registers, atomics) are absent from
  the denominator rather than covered by it.
- The fixture is full: every word in it decodes, so adding a word moves the
  denominator and fails `scripts/check-coverage.py` by design. Growing the
  fixture is a deliberate baseline move that has to be argued, not something
  that happens while fixing something else.
