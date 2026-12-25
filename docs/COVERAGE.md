# Coverage on real compiled AArch64

The committed coverage fixture answers one question: does the decoder handle
every instruction in a file we wrote. It cannot answer the question a reader
actually has, which is how much of real compiled AArch64 this engine handles.
This page records that measurement, how to reproduce it, and what it does and
does not mean.

## Corpus

- Debian trixie `libc6_2.41-12+deb13u6_arm64.deb`, downloaded from
  `https://deb.debian.org/debian/pool/main/g/glibc/` and extracted with
  `dpkg-deb -x`, giving `usr/lib/aarch64-linux-gnu/libc.so.6`.
- Function list:
  `readelf -sW libc.so.6 | awk '$4=="FUNC" && $3>0 && $7!="UND" {print $8}' | sed 's/@.*//' | sort -u`
  - 2,683 defined functions with a non-zero size.
- 141,048 instructions across those functions.

## How to reproduce

```text
cargo run --release -p proxy-bridge --example real_coverage -- libc.so.6 functions.txt
```

The example walks every name through the real `LoadedLibrary` and the real
`TranslatorBackend`. A function that fails is reported by the first instruction
that stopped it, decoded to name the cause. The instruction share is computed by
translating each distinct word once inside a two-instruction body, weighting by
how often that word occurs in the corpus, and treating a branch whose target
falls outside that tiny body as a target error rather than an unsupported
instruction.

## Result, measured 2026-12-25

| measure | value |
| --- | --- |
| instruction occurrences lowered | 133,149 of 141,048 (94.4%) |
| functions lowered end to end | 234 of 2,683 (8.7%) |
| instructions inside those functions | 1,850 of 141,048 (1.3%) |
| distinct words lowered | 29,735 of 32,240 |

Functions blocked, by the family of the first instruction that stopped them:

| functions | cause |
| --- | --- |
| 983 | branch target outside the function body |
| 361 | load/store forms the decoder refuses |
| 264 | branch, exception or system |
| 233 | SIMD and floating point |
| 180 | `SVC` (system call) |
| 123 | indirect branch or call (`BR`/`BLR`) |
| 96 | data processing immediate, other |
| 95 | add/subtract immediate |
| 4 | data processing register |

Instruction occurrences not lowered, by encoding family: SIMD and floating point
2,076; branch, exception or system 1,588 (of which `SVC` 365); load/store 1,216;
unclassified 933; data processing immediate 899; add/subtract immediate 423;
indirect branch 356; data processing register 43.

The most frequent single words are `0xd4000001` (`SVC #0`, 365 occurrences), the
32-bit compare-immediate forms `0x3100041f`, `0xb140041f`, `0xb13ffc1f` and
`0xb100041f` (640 together), `0x93407c00` (`SXTW`, 193), `0xd63f0040` and
`0xd63f0060` (`BLR`, 172), the SIMD pair moves (164), and 32-bit variable shifts
(49).

## What it means, and what it does not

The 983 functions that stop on a branch outside their own body are a property of
this measurement, not of the engine: the translator's contract is one function
body, and glibc ends most small functions with a tail call to a sibling. Excluding
them, whole-function coverage is dominated by three families the roadmap already
declares out of scope - SIMD and floating point, system calls, indirect calls -
which together are 46% of the missing instructions.

The in-scope remainder is small and specific: 32-bit compare-immediate forms,
32-bit pair loads and stores, post-index byte loads, and extended-register
arithmetic. Those are worth doing because a function fails on the first
instruction it meets, so each form unlocks whole functions rather than a
fraction of a percent.

The family classifier works from encoding fields rather than decoded
instructions, because these words are exactly the ones the decoder refuses. The
"unclassified" row is therefore a limit of the bucketing, not a statement about
the engine. This is one statically linked library, not a corpus of Android
vendor blobs, which would be the right population and which the project does not
have.
