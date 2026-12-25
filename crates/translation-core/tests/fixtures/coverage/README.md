# Decoder coverage fixture

`coverage_fixture.aarch64.so` is a committed binary so the coverage number is
measured over one fixed file instead of whatever happens to be installed.

- Source: `coverage_fixture.c`, six small integer functions.
- Built with: `clang --target=aarch64-linux-gnu -shared -fPIC -nostdlib -O1`
- Size: about 1.5 KiB, ELF64 aarch64 shared object.
- Measured by `python3 scripts/check-coverage.py`, which runs
  `cargo run -p translation-core --example coverage -- <fixture> --all` and
  compares the decoded count against `scripts/coverage-baseline.txt`.
