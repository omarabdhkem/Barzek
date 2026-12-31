<div align="center">

# Barzek

**A user-mode cross-ISA dynamic binary translation (DBT) engine: AArch64 to x86_64, in Rust.**

*Named after برزخ (barzakh), the barrier between two worlds.*

[![Rust CI](https://github.com/omarabdhkem/Barzek/actions/workflows/rust-ci.yml/badge.svg)](https://github.com/omarabdhkem/Barzek/actions/workflows/rust-ci.yml)
[![Release](https://img.shields.io/github/v/release/omarabdhkem/Barzek)](https://github.com/omarabdhkem/Barzek/releases)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
![Rust](https://img.shields.io/badge/rust-1.90%2B-orange)
![Status](https://img.shields.io/badge/status-alpha-yellow)

[What a run looks like](#what-a-run-looks-like) · [Instructions](#supported-instructions) · [Limitations](#limitations) · [Architecture](#architecture) · [Performance](#performance) · [Docs](#documentation) · [بالعربية](#نظرة-عامة-بالعربية)

</div>

---

Barzek translates AArch64 code to x86_64. That makes it a **user-mode cross-ISA
dynamic binary translator**: it runs one process's libraries inside that process, in the
family `qemu-user` and Rosetta 2 belong to, on the translating side rather than the
interpreting one. In the market's terms it is an application compatibility layer, and
the interface it implements is Android's `NativeBridgeItf`. [`docs/GLOSSARY.md`](docs/GLOSSARY.md)
says what the field's words mean and what this engine's own words mean.

`translation-core` is the engine: an AArch64 decoder, a reference interpreter, an
x86_64 translator, W^X executable memory, a persistent code cache, and the guest
side a library is loaded into - the ARM64 ELF loader, the code map it builds and
the guest memory the image is mapped in. It has no Android concepts in it, and it
is meant to be usable as a library on its own.

`barzek-cli` is the way in without Android: `barzek-run` loads a shared object,
calls one function and prints the result. It is the project's progress measure -
what it can print is what the engine can do - and it uses the same loader, map,
runtime and guest memory the Android integration does.

`proxy-bridge` is one integration on top of the engine: Android's
`NativeBridgeItf`, so that a library built for ARM64 can be loaded and called
through the interface ART already reserves for another CPU architecture. Android
is the first consumer of the engine, not its definition.

It is **not** an emulator or a complete JIT, and it cannot run Android apps.

**What `1.0.0` does not mean.** The number was declared before the project earned
it. No complete program runs on this engine yet: 89 of libc's 2,683 functions are
still refused, there is no register allocation, no code-cache invalidation, no
thunks for system libraries, and `isPathSupported` answers false with the reason "namespace-aware path loading is not supported". `1.0.0` here is
not a claim that the API is stable, that the engine is finished, or that the
software is fit for a consumer - the alpha warning above applies whatever the
number says. The tag stays where it is, because deleting a tag breaks every pin
and every link that points at it and rewriting history to hide a bad number is
worse than the bad number.

From here the project releases with **pre-release tags** - `v1.1.0-alpha.1`,
`v1.1.0-alpha.2`, `v1.1.0-beta.1` - until milestone M7 closes. A tag that says
`alpha` cannot mislead anyone about what it is.

The workspace carries **one version, `1.0.0`**, the same as the newest tag, and
`scripts/check-version.py` fails when the two disagree. Until 29 December 2026 the
two crates carried their own `0.6.0` while every tag said something else, so the
tree and the releases disagreed for four days and nothing noticed. The cost of
aligning them is real: a crate at `1.0.0` promises an API stability this engine
has not promised, and the number now moves with the release rather than with the
public types.

## What a run looks like, through the command-line tool

The tool writes its own fixture object if you do not have a shared object to
point it at, then runs one function of it:

```sh
cargo run -q -p barzek-cli --bin barzek-run -- --emit-fixture /tmp/libbarzek_images.so
cargo run -q -p barzek-cli --bin barzek-run -- /tmp/libbarzek_images.so add 20 22
```

```text
42
```

`add x0, x0, x1; ret` over the two arguments, loaded from a real ELF64 object,
translated, and run on the guest stack. `stack_round_trip` is the same tool over
a function that saves its argument on the stack and reads it back:

```sh
cargo run -q -p barzek-cli --bin barzek-run -- /tmp/libbarzek_images.so stack_round_trip 5
```

```text
5
```

Two libraries at once, each reading its own constant out of its own image:

```sh
cargo run -q -p barzek-cli --bin barzek-run -- --emit-pair /tmp/barzek-pair
cargo run -q -p barzek-cli --bin barzek-run -- --pair /tmp/barzek-pair/a.so /tmp/barzek-pair/b.so
```

```text
library 0x100000000
library 0x110000000
0xaaaa000011112222
0xbbbb000033334444
```

The two `library` lines are the guest windows the loader reserved - in a fresh
process the first two of the address space - and the two numbers after them are
what each library reads through its own address, with both resident.

**`42` here is a visibility check, not proof the path is right.** It shows each
library reading its own constant through its own window; it does not show a
callee returning a correct answer. What step 4 changed is that the translated code
reads the library's address at run time, so a translation no longer carries the
address it was compiled at: the test pins that by translating the same function at
two addresses and requiring the bytes to be identical. The loader gives each
library a reserved guest range and maps its image there (step 3), which is what
makes a second library possible at all.

## What a run looks like, through the Android integration

Real output, not a mock-up. This is the `proxy-bridge` integration, which is one
consumer of the engine: it loads a synthetic AArch64 shared object through the
exported `NativeBridgeItf` callbacks, asks for a trampoline, calls it, then asks
for one the subset cannot carry:

```sh
cargo test -p proxy-bridge --test e2e_native_bridge -- --nocapture
```

```text
initialize("arm64") -> true
isCompatibleWith(3) -> true, isCompatibleWith(6) -> false
isSupported(libsynthetic_arm64.so) -> true
loadLibrary(libsynthetic_arm64.so) -> 0x1
getTrampoline(handle, "add", "JJJ") -> 0x7f1e9f414000
add(20, 22) -> 42
getTrampoline(handle, "div", "JJJ") -> refused:
  getTrampoline: unsupported ARM64 instruction 0x04e0e3e0 at code offset 0
unloadLibrary(handle) -> 0, then -1 for the stale handle
```

Recorded on commit `8b7db1e`, Rust 1.101.0, x86_64 Linux. The refused word is
an SVE encoding: this engine targets baseline AArch64, so a word it will never
support is what the refusal path is for, and the comment beside the fixture says
why the example has to be one of those rather than an instruction the decoder
may learn later. The handles and the trampoline address are addresses from that
run and change between runs; the values after `->` that are not addresses are
asserted by the test. Two lines are
the project in miniature: `add(20, 22) -> 42` is guest ARM64 executed as
generated x86_64, and the refused trampoline names the encoding it could not
lower and where it sits, rather than returning a plausible wrong answer.

## Highlights

- **Two independent execution paths.** A translator and a bounded reference
  interpreter, compared on the return value, all 31 registers, `SP`, `NZCV` and
  the final guest memory image.
- **Checked against an outside judge.** A seeded generator emits 256 instruction
  sequences per run, and CI adjudicates the same corpus against `qemu-aarch64`.
- **Explicit refusal.** An instruction outside the subset is a
  `TranslationError` from both paths: never a partial translation, never a
  silent fallback.
- **W^X executable memory** and a 1,000,000-step budget charged on both paths.
- **Persistent code cache** keyed by the SHA-256 of the input ELF, used only
  when the host names a cache directory.

## Quick start

You need an x86_64 Linux host, Rust 1.90 or newer (edition 2024), and a C
compiler for the C11 ABI shim.

```sh
git clone https://github.com/omarabdhkem/Barzek.git
cd Barzek
cargo build --release   # artifact: target/release/libproxy_bridge.so
cargo test --workspace
```

Before sending a change, run the full validation gate:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo bench --no-run
```

Below Rust 1.90 the cdylib does not link at all: the compiler emits its own
anonymous version script and `ld` refuses to combine it with the named version
script in `crates/proxy-bridge/src/itf/exports.map`. That is why 1.90 is the
minimum rather than a preference.

## Supported instructions

| Group | Forms |
| --- | --- |
| Arithmetic, 64-bit | `ADD`/`SUB` (register, shifted register, immediate) |
| Arithmetic, 32-bit | `ADD`/`SUB` (shifted register, immediate) |
| Logical and moves, 64 and 32-bit | `AND`/`ORR`/`EOR` (shifted register, immediate), `MOV`, `MOVZ`, `MOVK`, `CSEL` |
| Shifts, 64-bit | `LSL`/`LSR`/`ASR` (immediate); `LSL`/`LSR` (register); `EXTR` |
| Multiply | `MADD`/`MSUB`, `UMULH` |
| Compare | `CMP` (register, immediate) |
| Branches | `B`, `BL`, `B.cond` (all conditions), `CBZ`/`CBNZ`, `TBZ`/`TBNZ`, `RET X30`; `BR` and `BLR`, dispatched at run time |
| Atomics and exclusives | `SWP` (all four orderings, 1, 2, 4 and 8 bytes), `CAS`/`CASA`/`CASL`/`CASAL` (4 and 8 bytes), `LDXR`/`LDAXR` and `STXR`/`STLXR` (1, 2, 4 and 8 bytes), against a per-context guest exclusive monitor |
| Memory | 64-bit `LDR`/`STR` (offset, pre-index, post-index, register offset) and `LDP`/`STP`; byte, halfword and word `LDR`/`STR` (unsigned offset, register offset); `LDRSW` (register offset) |
| Other | `ADRP`; hint instructions such as `NOP` and `BTI`, executed as no-ops |

Operand restrictions apply to some forms. Anything else returns
`UnsupportedInstruction` or `UnsupportedRegister`. A branch may leave the
function: when its target is an address the image holds, the block ends by
handing that address to the dispatcher, which enters a body start and refuses
anything else, and a `BR` whose register provably holds a bound GOT slot is
resolved to the callee that slot names before lowering. A target outside every
mapped region, or an address the map does not hold, is refused at translation
time by name - `CallTargetOutsideImage` or `InvalidBranchTarget` - rather than
jumped to.

## Limitations

- **Not a full-system emulator and not a complete ARMv8/v9 JIT.** Only the
  [supported instructions](#supported-instructions) run: no floating-point
  arithmetic, no SVE, NEON only in the forms that table lists, no system calls or
  exception handling, and 32-bit (W-register) support is partial.
- **Only six integer arguments are carried.** The trampoline forwards the six
  System V argument registers to `X0..=X5`. `getTrampoline` refuses a shorty
  that declares a seventh parameter, and refuses `F` and `D` parameters and
  returns, because floating-point registers are not marshalled; none of them can
  reach the guest as a silent zero.
- **The step budget is charged per basic block.** A translated block charges
  every executed guest instruction against the same 1,000,000-step budget the
  interpreter uses, and leaves with the interpreter's own error when it is
  spent. The charge happens at block entry, so the two paths can trip at points
  up to one block length apart.
- **No host pointers and no calls back into the host.** Guest memory is a
  private virtual image.
- **No ART integration.** Nothing here boots an app, loads a real OEM library
  end to end, or calls into the JVM.
- **No namespace isolation, TLS, constructors, or JNI support.** The loader
  rejects these explicitly where relevant. Relocations and `DT_NEEDED` dependency
  resolution left this list with v1.1 M1 (`d70652b`) and M2 (`41db9b1`).
- **Atomics are modelled for one guest thread, not validated as a memory model.**
  `SWP`, `CAS` and the `LDXR`/`STXR` pair lower against a per-context exclusive
  monitor, so a store-exclusive lands only while the monitor still names the
  address its load took - which is what a single thread needs. The
  `LDADD`/`LDCLR`/`LDSET` family and the pair forms `LDXP`/`STXP` are not
  decoded, and there are no litmus tests for ARM64/x86_64 ordering, so the
  acquire and release bits are treated as hints at one thread rather than
  modelled as a shared-memory contract. All four CAS orderings - `CAS`, `CASA`,
  `CASL` and `CASAL` - and the exclusive group's ordered spellings, `LDAXR` and
  `STLXR`, decode and lower to the same compare-and-swap, load and store as the
  plain forms, and the table above names all four for that reason.
- **No production security boundary.** This is a correctness-first proof of
  concept, not a sandbox between guest and host.
- **No external backend integration.** `DynamicBackend` is an adapter seam for
  the documented `oem_translate_function_v1` symbol. No upstream Berberis or
  Digitalis library is bundled or integrated, and those projects do not export
  the symbol today.
- **No Android application performance claims.** The numbers in
  [Performance](#performance) cover one synthetic fixture on the recorded hosts.

The exact ABI table, lifecycle, ownership and non-goals are in
[`docs/NATIVE_BRIDGE_CONTRACT.md`](docs/NATIVE_BRIDGE_CONTRACT.md).

## Architecture

```mermaid
graph LR
    ART["Android ART Runtime"] --> ITF["NativeBridgeItf<br/>C ABI · advertised contract v3"]
    ITF --> FFI["Rust FFI + W^X Exec Memory<br/>libproxy_bridge.so"]
    FFI --> TB["TranslationBackend<br/>trait"]
    TB --> TI["TranslatorInterpreterBackend<br/>translator first · interpreter fallback"]
    TB --> TR["TranslatorBackend<br/>no fallback"]
    TB --> IN["InterpreterBackend<br/>bounded reference interpreter"]
    TB --> DIG["External adapter<br/>Digitalis / Berberis<br/>(not bundled)"]
    FFI --> CACHE["SHA-256<br/>persistent code cache"]
```

The choice of backend is made once per function, before any guest code runs. The
NativeBridge trampoline path selects `TranslatorInterpreterBackend`, which falls
back to the bounded interpreter only when the translator reports an unsupported
instruction. The decoder accepts most words and the translator lowers most of
those, but not all of them: a word the decoder accepts can still be refused by
the translator - the indirect branch and call instructions among them since the
v1.1 M3 decode - and a word the translator refuses reaches the caller as a named
refusal rather than the interpreter. The fallback is still reached only for a
word the decoder itself rejects, and both backends refuse that one. The external
adapter is a documented ABI seam rather than an integrated upstream build.

| Crate | Contents |
| --- | --- |
| [`barzek-cli`](crates/barzek-cli) | `barzek-run`: load a shared object, call one function, print the result |
| [`proxy-bridge`](crates/proxy-bridge) | `NativeBridgeItf` C11 shim and Rust callbacks, trampolines, code-cache lookup |
| [`translation-core`](crates/translation-core) | AArch64 subset decoder, reference interpreter, x86_64 translator, W^X memory, SHA-256 cache, copy and CRC helpers, guest ELF loader and code map (`guest/`) |

## Performance

Summing a 1024-element `u64` array, `v1.0.0`, on a GitHub Actions
`ubuntu-latest` runner:

| Path | Median | Relative to native C, same run |
| --- | --- | --- |
| Interpreter (`ReferenceInterpreter`) | 6.10 µs | 24.47× |
| Translator (`TranslatorBackend` + bridge trampoline) | 3.31 µs | 13.29× |
| Native C reference | 0.25 µs | 1× |

This is one synthetic workload on one host, not an application benchmark. The
ratio is a within-host number and does not travel between machines; earlier
columns, the method and the host caveats are in
[`docs/BENCHMARKS.md`](docs/BENCHMARKS.md).

## Documentation

| Document | What is in it |
| --- | --- |
| [Translation model](docs/TRANSLATION_MODEL.md) | How code is translated |
| [Glossary](docs/GLOSSARY.md) | The field's words and this engine's own, each marked with the project it belongs to |
| [NativeBridge contract](docs/NATIVE_BRIDGE_CONTRACT.md) | ABI, ownership, lifecycle, non-goals |
| [Oracle](docs/ORACLE.md) | The randomized comparison against qemu |
| [Testing](docs/TESTING.md) | Test inventory and how to run it |
| [Coverage](docs/COVERAGE.md) | Real-code coverage measurement |
| [Relocations](docs/RELOCATIONS.md) | The v1.1 M1 problem statement and the types applied or refused |
| [Symbol binding](docs/SYMBOLS.md) | The v1.1 M2 problem statement: imports, resolution, refusals |
| [Benchmarks](docs/BENCHMARKS.md) | Benchmark method, hosts and full results |
| [Roadmap](docs/ROADMAP.md) | Milestones and the tags that shipped them |
| [Changelog](CHANGELOG.md) | Every tagged release with its pull requests |

## Contributing

Read [`CONTRIBUTING.md`](CONTRIBUTING.md) before opening a pull request, and
[`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md) for community expectations. Security
reports go through [`SECURITY.md`](SECURITY.md), not public issues.

## Releases

A release is cut by `.github/workflows/release-artifacts.yml`. It runs the
same gate as CI, then builds two bundles and checks them before anything is
uploaded: a runtime bundle (`libproxy_bridge.so`, `README.md`, `LICENSE`,
`SHA256SUMS.txt`) and a clean source bundle with no agent or dev files in it.
The same workflow can be dispatched by hand with a tag and `dry_run: true`,
which builds, verifies, and prints the asset names, sizes and checksums
without uploading anything or touching the release page.

## Credits and license

The design references are [AOSP
Berberis](https://android.googlesource.com/platform/frameworks/libs/binary_translation/+/refs/heads/main/)
and [Digitalis](https://github.com/DigitalisX64/digitalis). No code from either
is vendored, built or linked here; they are references and a documented
integration seam. The `NativeBridgeItf` layout follows the public ART header
`libnativebridge/include/nativebridge/native_bridge.h`.

## نظرة عامة بالعربية

`Barzek` نموذج أولي (proof of concept) لواجهة Android
`NativeBridge`: يحمّل مكتبة أصلية مبنية لمعمارية ARM64 (ملف ELF64 من نوع
`ET_DYN` بمعمارية `EM_AARCH64`) عبر الواجهة الرسمية `NativeBridgeItf`، ثم
يترجم مجموعة صغيرة من تعليمات ARM64 إلى `x86_64` وينفّذها على المضيف.

**ما يعمل فعلاً في هذه النسخة:**

- واجهة `NativeBridgeItf` مكتوبة بشيم C11 بعقد معلن للإصدار 3، مع تخطيط
  بنية متوافق مع تعريف الإصدار 6، وتوجيه الاستدعاءات إلى تنفيذ Rust داخل
  `libproxy_bridge.so`.
- محمّل صغير لصور ELF64 (`ET_DYN` / `EM_AARCH64`) يعالج مقاطع `PT_LOAD`
  والرموز الديناميكية، مع معاملة الصورة الأصلية كبيانات غير قابلة للتنفيذ.
- مترجم من ARM64 إلى `x86_64` يدعم الـflags والفروع والـloops. المُفكِّك يقبل
  معظم الكلمات، والمترجم يترجم معظم ما يقبله، وليس كلّه: كلمة يقبلها المُفكِّك
  قد يرفضها المترجم بالاسم - ومنها تعليمتا الفرع والاستدعاء غير المباشرين منذ
  فكّ ترميز v1.1 M3 - وتصل الكلمة التي يرفضها المترجم إلى المستدعي كرفض
  مُسمّى، لا إلى المفسّر: الرجوع إلى المفسّر لا يحدث إلا لكلمة يرفضها المُفكِّك
  نفسه، وتُرفض حينها بخطأ صريح من المسارين، دون ترجمة جزئية ودون رجوع صامت.
- التعليمات المدعومة: العمليات الحسابية والمنطقية، والإزاحات، والمقارنة،
  والفروع، والتحميل والتخزين، مع دعم جزئي لصيغ 32-bit. التفاصيل في
  [الجدول](#supported-instructions)، وأي تعليمة أخرى تُرفض بخطأ صريح.
- ذاكرة تنفيذية بتقييد `W^X`: تخصيص قابل للكتابة ثم تحويله للتنفيذ فقط.
- كاش دائم ببصمة SHA-256 موصول بمسار الـtrampoline.
- إعادة التموضع (v1.1 M1): تُطبَّق أنواع `ABS64` و`GLOB_DAT` و`JUMP_SLOT`
  و`RELATIVE` وجدول `RELR`، ويُرفض أي نوع آخر بخطأ يسمّي النوع والإزاحة والرمز.
  التفاصيل في [RELOCATIONS.md](docs/RELOCATIONS.md).
- ربط الرموز (v1.1 M2): تُحلّ الاستيرادات، ويُرفض ما لا يُوجد بخطأ يسمّي الرمز.
  التفاصيل في [SYMBOLS.md](docs/SYMBOLS.md).

**ما لا تعمله النسخة الحالية:** ليست محاكيًا كاملًا ولا مترجمًا JIT كاملًا
لمعمارية ARMv8/v9، ولا يوجد تكامل مع ART، ولا دعم لـNEON/SVE أو
TLS أو JNI، ولا عزل مساحات أسماء.

**قيود مهمة:**

- يُمرَّر ستة معاملات صحيحة كحد أقصى؛ الـshorty الذي يعلن معاملًا سابعًا يُرفض
  في `getTrampoline` بدلًا من أن يصل صفرًا.
- معاملات `F` و`D` غير مدعومة، والـshorty الذي يستخدمها يُرفض صراحةً.
- الكود المترجم يستهلك من نفس ميزانية الخطوات (1,000,000) ويخرج بخطأ المفسّر
  نفسه عند نفادها.
- لا دعم لمؤشرات المضيف (host pointers) ولا للاستدعاء الراجع إلى المضيف.

الأرقام المنشورة في قسم Performance قياسات لاختبار اصطناعي واحد على
الإصدار v1.0.0 وعلى مضيف واحد. الأعمدة الأقدم والطريقة وتحذيرات المضيف في
`docs/BENCHMARKS.md`. وليست أرقام أداء لتطبيق Android.

---

<div align="center">

**[Apache-2.0](LICENSE)** · Rust and a C11 ABI shim.

</div>
