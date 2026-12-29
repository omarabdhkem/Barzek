# Changelog

Every release this project has tagged, newest first. It was written after
v1.0.0 by reading the tags and the merged pull requests behind them, so an entry
says what the pull requests that made the tag said they did. Where a tag carries
a headline, the annotation supplies it and the entry quotes it.

What this file does not claim:

- It is not a support matrix. Only the tip of `main` is supported and pre-1.0
  tags are not patched; see [`SECURITY.md`](SECURITY.md).
- It is not a plan. [`docs/ROADMAP.md`](docs/ROADMAP.md) records what was
  planned, including where the plan turned out to be wrong.
- It is not a compatibility promise. The supported instruction set is the one
  in the README, and it changes with the code, not with this file.

The version order is the owner's: 0.1 through 0.10, then 1.0 as the first
complete release, with no number skipped. The `-alpha` suffix marks the releases
where the project did not yet claim its milestone was done. Dates are tag dates.

The labels follow the same order, and they are the owner's too: `v0.1.0-alpha`
through `v0.6.0-alpha` are alpha, the releases from `v0.7.0` to `v0.10.0` are
betas, and `v1.0.0` is the full release. A label is not a rename. Every tag keeps
the name it was published under, so the suffix on the tag and the word on the
release page can differ, and where they do, the release page carries the label and
the tag carries the history.

## Unreleased

On `main` after v1.0.0, not tagged.

- `fix`: the version. The two crates carried `0.6.0` while the project was tagged
  `v1.0.0`, so the tree and every release disagreed and nothing failed. The
  workspace now carries one `1.0.0` in `[workspace.package]`, both crates inherit
  it, and `scripts/check-version.py` fails when it and the newest `v*` tag
  disagree. The next release sets that one line and tags the same number.

- `chore`: the repository is renamed to Barzek. Crate names do not change:
  `proxy-bridge` and `translation-core` are what the code is called, and the
  published paths stay as they are. Old URLs redirect.

- `docs`: measure coverage on real compiled AArch64: a harness that compiles a
  Debian `libc.so.6` function by function through the translator and reports
  what lowers end to end, with the provenance of the object it measures (#70).
- `docs`: say what the interpreter fallback does now, after the v0.5 M3
  translator made the old description wrong (#69).
- `fix`: align the stack at the helper calls a translated block makes, so a
  helper that needs 16-byte alignment gets it (#68).
- `fix`: keep no persistent cache unless the host names a directory, so a
  translation cannot outlive the process that made it by accident (#67).
- `fix`: refuse a cache root other users can write, cap the ELF read before
  allocating, and pin the workflow actions by commit SHA (#65).
- `docs`: state the fixed limits of the bridge instead of the defect list it
  used to carry (#64).
- `fix`: refuse method signatures the trampoline cannot marshal, and bound
  translated execution with a step budget that reports an exhausted budget the
  way the interpreter does (#63).
- `docs`: correct the README where it overstated lowering and shift support, and
  stop describing v0.8.0 as the previous release (#60, #61, #62).

## v1.0.0 - 2026-12-25

"v1.0.0: the first complete release". The milestone the roadmap was written
toward: the interpreter and the translator behind one `NativeBridgeItf`, a
differential harness that adjudicates them against each other and against an
emulator, a persistent code cache, and a README whose claims are checked against
the code.

- M4b part two: the randomized corpus adjudicated under `qemu-aarch64`, so a
  translation is compared with a real AArch64 execution and not only with the
  interpreter (#58).
- Release packaging, version bump and the v1.0.0 tag (#59).
- Three limits that earlier releases stated stopped being true here and were
  fixed rather than deleted: a seventh argument reaching the guest as zero, `F`
  and `D` parameters accepted although floating-point registers are not
  marshalled, and translated code having no step limit. The first two are
  refused at `getTrampoline`; the third is charged against the same
  1,000,000-step budget the interpreter uses (#63).

## v0.10.0 - 2026-12-25

M4b part one: the randomized corpus adjudicated against the interpreter and the
translator, running in the differential CI job. Part two, the qemu-aarch64
adjudication, was written and green locally at this point and stayed out of CI
until it was deterministic there (#57).

## v0.9.0 - 2026-12-25

Register forms of `LSL` and `LSR` (`lsl Xd, Xn, Xm`, `lsr Xd, Xn, Xm`), which
had fallen back to the interpreter, plus a roadmap and README truth pass (#56).
The lowering loads the two register operands into `RAX` and `RCX` and emits
`shl rax, cl` / `shr rax, cl` as raw bytes, because the `x86` backend emits from
a table and has no variable-shift row. `is_supported` and the `lower` match name
the same 70 variants, so the backend fallback is reachable only when the decoder
refuses a word; the match is exhaustive, so a decoded variant with no arm is a
compile error rather than a silent fallthrough. `TRANSLATOR_CACHE_VERSION` is 8.
The benchmark table was re-measured on this engine rather than left at its
v0.5.0-alpha numbers.

## v0.8.0 - 2026-12-25

"feat(translation-core): lower register-offset loads and stores": the load and
store forms whose address comes from a register offset, not only from an
immediate (#55).

## v0.7.0 - 2026-12-25

"v0.7.0: EXTR funnel shift encoding and differential coverage for the multiply
and extract families".

- `EXTR` is encoded through the `SHRD` immediate form, and the multiply and
  extract families gained differential coverage (#54). `v0.7.0` also added
  `ADRP`.
- A translated block stops at its first memory fault instead of continuing with
  a result it cannot trust (#45).
- The README was brought back in line with the v0.6.0 code (#46).

## v0.6.0-alpha - 2026-12-24

"release: bump crate versions to 0.6.0". Decoder coverage widened to 84.9% of
the instructions in an AArch64 libc (#44): every general-purpose register, the
full `B.cond` condition set, hint instructions, several 32-bit (W-register)
forms, and byte, halfword and word loads and stores.

## v0.5.0-alpha - 2026-12-24

"release: v0.5.0-alpha". The milestone the v0.5 plan described, reached in
order:

- M1: the interpreter and the translator became separate backends (#21).
- Community files, the roadmap and the release validation gate (#22).
- M2: the differential harness across both backends (#23).
- Release verification and packaging from the tree rather than a fixed file
  list (#24, #25), and the benchmark workflow on `main`, keyed by CPU (#26).
- Per-call trampoline memory, fault reporting and honest CI (#31), refusal of
  method shorties the bridge cannot honour (#32), a differential test driven by
  the real ARM64 decoder (#33), `u64::MAX` from a failed dispatch (#34), and
  per-call guest memory (#35).
- `SUB` destination aliasing in the x86_64 encoder (#36).
- M4: flags and control flow (#37).
- M5: the persistent trampoline code cache (#38).
- A decoder coverage example (#39).
- M6: interpreter, translator and a native C reference measured together (#40).
- The v0.5 definition of done proved end to end (#41), and the delivery rules
  folded into the sections that own them (#42).
- The translator v1 straight-line lowering and the interpreter fallback that
  the README had been describing before it existed (#29, #30), `chore: audit`
  P0 items (#31's branch), and agent files untracked (#27).

## v0.4.0-alpha - 2026-12-23

"release: v0.4.0". The v0.4 pull requests #14-#17 were reconciled into one
branch before this tag (#19).

## v0.3.0-alpha - 2026-12-18

"Release v0.3.0-alpha: NativeBridgeItf ABI adapter, W^X executable memory, and
minimal ARM64 execution PoC". The workspace was purified to
`translation-core` and `proxy-bridge` (#10), and the `NativeBridgeItf` ABI
contract was established with the ARM64 proof of concept behind it (#13).

## v0.2.0-alpha - 2026-12-18

"Release v0.2.0-alpha: Add translation-core with mmap AOT cache, AVX2/SSE4.2
paths, and Digitalis submodule". A README landing page (#6), a clearer statement
of maturity and upstream scope (#7), the high-speed translator core (#8), and
the translation cache with its SIMD primitives (#9).

The Digitalis submodule named in that headline was later dropped: upstream
projects are external references only now (see `CONTRIBUTING.md`).

## v0.1.0-alpha - 2026-12-18

"Release v0.1.0-alpha: Initial Rust OEM Bridge Toolkit". The workspace, its CI
and its governance files (#1, #2), an OEM ROM analyzer (#3), and the first
architecture docs and test fixtures.
