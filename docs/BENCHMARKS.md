# Measured performance

This is the method and the full result table behind the summary on the front
page. Nothing here is a claim about Android application performance: the
workload is one synthetic fixture on the hosts named below.

`cargo bench -p translation-core --bench backend_comparison` runs the
`ARRAY_SUM` fixture from
`crates/translation-core/tests/fixtures/arm64_algorithms.rs`: a loop with
`CBZ`/`CBNZ` conditionals and post-index `LDR` memory accesses that sums a
1024-element `u64` guest array (8 KiB) with wrapping 64-bit `ADD`. All three
paths receive the same input, a deterministic non-zero ramp `1, 2, ..., 1024`
written into the array before Criterion starts timing. The interpreter
executes the `InterpreterBackend` plan through `ReferenceInterpreter::execute`
over a `GuestMemory` holding the ramp; the translator lowers the fixture once
with `TranslatorBackend` and runs the generated x86_64 code through the
bridge's public `create_translated_trampoline`. That stub allocates a fresh
`GuestMemory` on every call, so the translator timing includes the allocation.
The benchmark adds a small wrapper that points the block at a caller-owned
`GuestMemory` holding the same ramp while it runs.
The native C reference implements the same array-sum algorithm in
`crates/translation-core/benches/backend_comparison_reference.c`, compiled at
benchmark start with the system C compiler (`-O2`) and called directly on the
same ramp. Translation and C compilation happen before Criterion starts timing,
and setup asserts that all three paths return the same non-zero result.

Medians are the `median.point_estimate` values from Criterion's
`estimates.json`. Two hosts are behind this table and their rows are not
comparable: the `v0.5.0-alpha` and `v0.9.0` rows were measured in a 4-vCPU
GitHub Codespace, and the `v1.0.0` row on a GitHub Actions `ubuntu-latest`
runner. The native C row shows what that difference does on its own, so compare
rows within one host, and compare a managed path to the native reference from
the same run. That ratio is a within-host number and does not travel between
machines.

The `v0.9.0` row's environment line used to name the CPU and the compiler but
not the host, which made it read as a runner measurement. It was a Codespace
measurement. The line is corrected here and the numbers are unchanged.

| Path | `v0.5.0-alpha` | `v0.9.0` | `v1.0.0` |
| --- | --- | --- | --- |
| Interpreter (`ReferenceInterpreter`) | 12.810015 µs | 13.800280 µs | 6.100598 µs |
| Translator (`TranslatorBackend` + bridge trampoline) | 6.320022 µs | 6.963660 µs | 3.314313 µs |
| Native C reference (`array_sum.c`) | 0.375460 µs | 0.375000 µs | 0.249300 µs |
| Interpreter ÷ native C, same run | 34.12× | 36.80× | 24.47× |
| Translator ÷ native C, same run | 16.83× | 18.57× | 13.29× |

Hosts: the first two columns are a 4-vCPU Codespace with CPU `AMD EPYC 7763
64-Core Processor`; the third is a GitHub Actions `ubuntu-latest` runner
(workflow run `51747519524`, commit `876bafd`). The native reference
moved 1.50× between the two hosts, and the managed paths moved more than that,
so the ratio changed with the host rather than with the engine: `v1.0.0` added a
randomized differential oracle and changed no lowering. The lower ratios in the
third column are a host effect, not a speedup claim.

Between the two Codespace columns the host is the same (native C within 0.1%),
so that comparison is real: `v0.6` through `v0.9` made the interpreter 7.7%
slower and the translator 10.2% slower than `v0.5.0-alpha`. What grew in
between: arithmetic immediates with flags, MADD/MSUB/UMULH/EXTR, `mov Xd, xzr`,
register-offset loads and stores, and the register forms of LSL and LSR. Each
of those widened the decode and execute tables and the lowering match that runs
on every instruction, which is where the time went.

These are synthetic fixture measurements, not Android application numbers.
