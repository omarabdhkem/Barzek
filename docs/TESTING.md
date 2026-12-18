# Testing and benchmarking

This document describes the verification and measurement environment of the
workspace, what is actually covered today, and what cannot be covered until
the translator and the NativeBridge adapter exist.

## CI layout

- `.github/workflows/rust-ci.yml` runs on pull requests to `main` and is the
  strict merge gate: `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`, and `cargo bench --no-run`.
- `.github/workflows/testing-bench.yml` runs on pushes to the permanent
  `testing` branch and on manual `workflow_dispatch`. It repeats formatting,
  Clippy, and test checks, then runs `cargo bench --workspace` and archives the
  Criterion output as a GitHub Actions artifact. It never commits results back
  to Git.

`main` is not modified directly. The `testing` branch is created from `main`
and is the only place where benchmark runs are archived.

## Local verification

Run from the workspace root:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench --no-run
```

To produce Criterion reports locally, run the benchmarks:

```sh
cargo bench --workspace
```

The HTML report is written to `target/criterion/report/index.html`; the raw
per-benchmark JSON (for example `estimates.json` and `benchmark.json`) is
written under `target/criterion/<group>/<benchmark>/`.

## What is tested today

The workspace contains no translator, so the tests cover only the two
existing crates.

### `translation-core`

Unit tests in `crates/translation-core/src/code_cache.rs`:

- A code blob is stored and looked up by `ElfDigest`, which is the SHA-256
  digest of the ELF input bytes.
- The backend identity is part of cache selection: a cache written by one
  backend build is not returned to another.
- A corrupted cache file (truncated or invalid header/payload) is rejected as
  `CacheError::Corrupt` instead of being returned as translated code.
- An empty payload is rejected with `CacheError::EmptyPayload`.

Unit tests in `crates/translation-core/src/simd_bridge.rs`:

- `copy_bytes` copies the full source, including the vectorized part and the
  tail, and leaves the unused destination tail untouched.
- A destination shorter than the source is reported as `CopyError`.
- CRC-32C matches the standard check value (`0xE3069283` for `"123456789"`).
- The portable software CRC-32C result matches the runtime-dispatched
  (SSE4.2 when available) result.

### `proxy-bridge`

The unit test in `crates/proxy-bridge/src/lib.rs` checks the exported ABI
version and that `oem_bridge_call_i64` forwards a `Some` callback with a `u64`
argument and returns `-1` when the callback is `None`.

This is a smoke test of the in-process Rust representation of the C-ABI
surface. It is not a comprehensive proof of C-ABI safety: no external C
caller, symbol-loading test, unwind boundary test, or sanitizer run is
performed today.

## What is benchmarked today

`crates/translation-core/benches/translation_bench.rs` measures:

| Benchmark | What it measures |
| --- | --- |
| `translation-kernel-throughput/copy-1mib` | Throughput of `copy_bytes` on a 1 MiB buffer. |
| `translation-kernel-throughput/crc32c-1mib` | Throughput of CRC-32C on a 1 MiB buffer. |
| `mapped-cache-lookup/64-kib-code` | Latency of a `CodeCache::lookup` for a 64 KiB payload, including file validation and the copy into an anonymous mapping. |

There is no benchmark for actual instruction translation, because no
translator exists in this workspace.

## Downloading and comparing Criterion artifacts

Each `testing-bench` run uploads an artifact named:

```text
criterion-report-<branch>-<commit-sha>
```

for example `criterion-report-testing-1a2b3c4d...`. The artifact contains
`metadata.txt` (commit SHA, branch, UTC timestamp, runner, Rust/Cargo
versions, and CPU information from `lscpu`) and the whole `target/criterion`
directory.

With the GitHub CLI:

```sh
# List recent runs of the benchmark workflow on testing.
gh run list --workflow testing-bench.yml --branch testing

# Download the artifact of a specific run.
gh run download <run-id> --name criterion-report-testing-<sha> --dir artifacts/<sha>
```

The same artifact can be downloaded from the run page in the GitHub Actions
web interface.

To compare two runs:

1. Download both artifacts into separate directories (for example
   `artifacts/<sha-a>` and `artifacts/<sha-b>`).
2. Open each `target/criterion/report/index.html` and compare the per-benchmark
   estimates (mean, median, standard deviation).
3. Or compare the raw JSON, for example
   `target/criterion/translation-kernel-throughput/copy-1mib/new/estimates.json`.
4. Check `metadata.txt` first: results from different CPUs, runner types, or
   Rust versions are not directly comparable.

Criterion's automatic "change" detection only compares against the previous
run in the same local `target` directory. Cross-artifact comparison is a manual
step; there is no automated comparison dashboard, and results are never
written back to Git. Artifacts are subject to the repository's GitHub Actions
artifact retention setting.

## Current testing boundaries

The following categories cannot be tested yet because the ARM64-to-x86_64
instruction translator and the `NativeBridgeItf` adapter are not implemented:

- **Instruction correctness** — no decoder/encoder exists, so there is no
  per-instruction semantic test.
- **Differential testing** — there is no reference translator or upstream
  backend integration to compare outputs against.
- **Memory-model litmus tests** — there is no generated translated code and no
  concurrency model to exercise.
- **End-to-end Android app execution** — there is no `NativeBridgeItf`
  implementation and no device or emulator harness that could load and run an
  Android application through it.

When those components land, the expected additions are instruction-level
golden tests, differential runs against a reference, litmus tests for the
memory model, end-to-end execution on Android, and benchmarks of translation
throughput and cache impact.
