# ARM64→x86_64 and the reverse: what Digitalis, teto, Berberis, nb-qemu, box64, FEX and Rosetta actually do

## What this is

An arm64-to-x86_64 translation study gathered on 26 December 2026 as evidence for what this engine does differently from the projects it is measured against. Every claim in it is sourced per section, in the section where it appears. Contributor-written issue reports cited in it are evidence that a failure happened, not evidence that it was fixed: where the study cites an issue, read it as a report, not as a resolution.

This is a reference document. It is not a summary of the engine's own coverage, and the numbers in `docs/COVERAGE.md` and the claims register remain the ones this repository stands behind.

Evidence record for the study requested 26 Dec 2026. Every claim below is either sourced to a URL I read or labelled as inference. Repos were read as tarballs at the branch named, not from memory of the projects.

Sources read:

- Digitalis: https://github.com/DigitalisX64/digitalis (branch `android16`), docs/how-it-works.md, docs/benchmarking.md, docs/benchmark-results.md, docs/unsupported-opcodes.md, docs/integrating-digitalis.md, docs/RELEASE_NOTES.md, issues #1–#5
- teto: https://github.com/denialwm/teto (branch `droidloom`), README, issues #1–#6, https://denialwm.github.io/droidloom/teto/
- Berberis upstream: https://android.googlesource.com/platform/frameworks/libs/binary_translation/ (+ tree listing of interpreter/, lite_translator/, heavy_optimizer/, native_bridge/, runtime_primitives/, instrument/, docs/)
- Google tracker: https://issuetracker.google.com/issues/527110903
- nb-qemu: https://gitlab.com/android_translation_layer/qemu-based-native-bridge/nb-qemu
- QEMU TCG: https://www.qemu.org/docs/master/devel/tcg.html
- box64: https://github.com/ptitSeb/box64 (main), README, docs/USAGE.md, src/libtools/signals.c, src/libtools/sigtools.c; https://box86.org/index.php/2021/06/game-performances/
- FEX: https://github.com/FEX-Emu/FEX (main), Readme.md, FEXCore/Readme.md, docs/SourceOutline.md, docs/ProgrammingConcerns.md, FEXCore/include/FEXCore/Config/Config.h, Source/Tools/LinuxEmulation/LinuxSyscalls/SyscallsSMCTracking.cpp; https://github.com/FEX-Emu/FEX/discussions/5349; https://fex-emu.com/FEX-2406/; https://fex-emu.com/Scourge-of-emulation/; https://www.phoronix.com/news/FEX-2508-Emulator
- Rosetta: https://developer.apple.com/documentation/apple-silicon/about-the-rosetta-translation-environment
- Windows on Arm: https://learn.microsoft.com/en-us/windows/arm/apps-on-arm-x86-emulation; https://www.theverge.com/2024/6/26/24186432/microsoft-windows-on-arm-qualcomm-copilot-plus-pcs-prism-emulator
- Independent Digitalis measurement: https://github.com/Mhsbrian/OpenBook/blob/main/docs/digitalis.md
- Barzek: https://github.com/omarabdhkem/Barzek README

---

## Part 1 — Digitalis and teto

### 1.1 They are one engine, not two

teto's README says it is derived from Digitalis and AOSP Berberis, keeps the `berberis_*` targets, filenames, symbols and the AOSP path `frameworks/libs/binary_translation`, and only renames the project. The tarball carries Digitalis-era directories (`android_api/digitalis_extra_proxy/`, `android_api/digitalis_libgui_stub/`) next to arm64 backend dirs (`interpreter/arm64`, `lite_translator/arm64_to_x86_64`, `heavy_optimizer/arm64`). teto adds Droidloom-specific work: Android-compatible memory reservations, FPCR rounding corrections, ARM64 breakpoint/ptrace, guest JNI function-table isolation.

So question 1 has one answer for the core, with teto as a downstream fork that fixes app-level failures. Treat any architectural statement about teto as a statement about Digitalis unless the Droidloom list says otherwise.

### 1.2 How it translates

Three tiers, and the tiering is upstream Berberis, not Digitalis:

- **Interpreter.** `InterpretInsn` decodes one guest instruction and executes it against `ThreadState`. Digitalis adds `InterpretBatch` (reuses decoder/interpreter objects, up to 500 instructions, ~3x faster than per-instruction construction per docs/how-it-works.md §6).
- **Lite translator (first gear).** Single pass, region-based, emits x86_64 bytes directly per instruction, local register allocation only. A region runs from a start PC until an unconditional branch/call, a backward conditional branch, or SVC; conditional forward branches do not end it. Unsupported instruction ⇒ `success_ = false`, the successful prefix is re-translated and installed, the failing PC is marked `kInterpreted` permanently (so it can never gear up). SVC is lowered inline (flush registers, mirror MXCSR to FPSR, call `RunGuestSyscall`, dispatch to pc+4), not bailed.
- **Heavy optimizer (second gear).** Lowers a whole region to SSA `x86_64::MachineIR` via `HeavyOptimizerFrontend`, then `GenCode` does liveness, global linear-scan register allocation, guest-context load/store elimination, loop-invariant hoisting. Gear-up fires at `kGearSwitchThreshold` = 1000 invocations and only for regions ≥ 20 guest instructions (`kDefaultGearUpMinInsns`, env-overridable). A heavy bail re-lites the region and it settles at lite forever.
- **Default mode is two-gear.** Upstream `runtime/riscv64/translator_x86_64.cc` sets `g_translation_mode = TranslationMode::kTwoGear`; modes are `kInterpretOnly`, `kLiteTranslateOrInterpret`, `kTwoGear`. So the RISC-V upstream already has the two-gear design; what Digitalis added is the entire ARM64 backend (decoder, interpreter semantics, lite translator, heavy frontend) plus ARM64 syscall mapping, guest loader paths, proxy coverage, binfmt_misc parity and a product makefile.
- **Eager translation.** Threshold 0 on first encounter: every region is translated at first execution, no warm-up interpreter phase.

**Self-modifying code.** ARM64 has no `flush_icache`; user-space JITs signal rewritten code with `IC IVAU, Xt`. The interpreter's `IcIvau()` calls `InvalidateGuestRange()`; the lite translator ends its region at `IC IVAU` so the interpreter performs the invalidation; `DC CVAU` is a NOP. `TranslationCache` tracks each entry's guest range and invalidates overlapping translations when guest code is updated (`InvalidateGuestRange`, `translation_cache.h` comments; `runtime/translator.cc`). Digitalis's release notes credit `IC IVAU` invalidation as a fix that closed a PCRE2 stale-translation crash. **Inference:** this is invalidation-on-notification, not write-protect-and-trap. A guest that rewrites code without issuing `IC IVAU` would keep running stale translations; the design assumes Android's JITs do the right thing. There is no checksum/guard-page scheme like QEMU's or box64's.

**Indirect branches.** `TranslationCache` is a guest-PC → host-code-pointer table. Reads are lock-free atomic loads, writes are mutex-protected. The dispatch loop `ExecuteGuest()` reads the PC, checks pending signals, loads the code pointer, and calls `berberis_RunGeneratedCode`. With direct dispatch on (`allow_dispatch = true`), generated code looks the target up in the same cache and jumps straight there, so consecutive regions chain without returning to the loop. Special entry points (`kEntryNotTranslated`, `kEntryInterpret`, `kEntryTranslating`, `kEntryStop`, `kEntryInvalidating`, …) turn cache misses into translation or interpretation. **Inference:** this is a hash-table-style global dispatch with no inline caches or per-branch monomorphic caching at branch sites; a hot indirect call pays a table lookup every time.

### 1.3 How it plugs into Android

Digitalis implements `NativeBridgeItf` v8 and stays compatible back to v2. Per docs/how-it-works.md §16 and §20:

- `initialize()` builds the guest loader, spawns the guest thread, loads ARM64 linker/libc/vDSO from `/system/lib64/arm64/`.
- `loadLibraryExt()` tries the guest loader, falls back to host `dlopen`.
- `getTrampolineWithJNICallType()` builds x86_64 wrappers that marshal into guest execution.
- `createNamespace()`/`linkNamespaces()` create paired guest+host linker namespaces and link them, whitelisting `linux-vdso.so.1`.
- `getSignalHandler()` returns the handler that routes host SIGSEGV into guest signal delivery.
- Guest vDSO is loaded by TinyLoader and passed via `AT_SYSINFO_EHDR`; without it the guest linker loads a duplicate with no trampolines registered.
- `guest_state_accessor` reads guest registers from a TLS slot for `debuggerd`.
- binfmt_misc `arm64_exe`/`arm64_dyn` handlers let `execve`-spawned ARM64 binaries run.
- The image is built as an AOSP product (`sdk_phone64_x86_64_digitalis`), with an artifact allowlist of 74 paths: 21 `libberberis_proxy_*.so`, 43 guest ARM64 system libs, `libberberis_arm64.so`, `libberberis_exec_region.so`, ARM64 `app_process64`/`linker64`, the binfmt magic files, program runners, `berberis.rc`, `ld.config.arm64.txt`.

**What that constrains.** The translator is not a program, it is a system partition. It must be built inside a matching AOSP tree (teto's builds "load only in a matching Android" per its README), it must ship the guest's libc/linker/proxies from that same tree (OpenBook notes that with Android 16 guest libs, `libandroid` alone lacked 43 exports), it must satisfy the AOSP artifact-allowlist check, and it must live with Google's decisions: issue 527110903 records Google saying the arm64 CPU-emulation modules are intentionally closed-source, that there are no plans to open them, and that external patches for arm64 CPU emulation in AOSP are not accepted. There is no upstream path.

nb-qemu sits on the same interface from the other side: it is ATL's NativeBridge (not an AOSP device image), links a patched static QEMU into `libnb-qemu.so`, generates host and guest thunks from `.def` files, needs guest libs extracted to a sysroot, and is invoked with `-XX:NativeBridge=...`. Its README says it supports arm and aarch64 targets on x86/x86_64 hosts, and that an arm64 Berberis backend would probably make it obsolete.

### 1.4 Speed claims, with numbers

Digitalis is the only one of the four that publishes a benchmark suite with a method:

- `docs/benchmark-results.md`: run `20261019-230410`, 162 records, 23 workloads, four modes (interpret, lite, two-gear, native). Examples: bcrypt cost8 794.23 ms → 12.50 ms lite (63.5x over interpreter) against 9.25 ms native (1.4x slower than native); secp256k1 ecdh 4.3x slower than native; zstd compress level 9 1.4x slower; yoga layout 3.7x slower. Cells above 10% relative IQR are marked unreliable and must not be quoted.
- `docs/benchmarking.md`: standalone bcrypt binaries, same NDK compiler and bionic, measured 2026-08-02: two-gear 1.53x native time (~65% of native), lite 1.71x. Explicit rule: report per-workload, never one headline speedup, and use % of native as the honest metric.
- Release notes: one lite-coverage fix moved Geekbench 6.7.1 from 369 to 455 single-core (+23%); 3DMark Wild Life described as running at 88% of native (end-to-end, GPU-bound, so not a translator score); heavy tier ~2x lite on a register-pressure kernel.
- Independent: OpenBook (github.com/Mhsbrian/OpenBook) measured CoreMark ratios of 0.394/0.399 (executable/in-app) in Cuttlefish and 0.361/0.351 on a G14 laptop, against libndk_translation's 0.457/0.456 on Google's emulator image — i.e. Digitalis at roughly 65% of the closed translator's speed on the same VM. Same document: 15 of 17 arm64-only entries run under Digitalis vs 13 of 16 under libndk_translation.

teto publishes no benchmark I could find. The builds page lists archives and checksums only. The only numbers in its issues are crash/no-crash durations (e.g. 36:50 of runtime under MAP_32BIT exhaustion) and translated-block counts (~1.7M).

Upstream Berberis: no numbers in the README, only "Android CTS and some Android apps run with the current set of implemented instructions" (about RISC-V vector coverage).

nb-qemu: no benchmark, no speed claim in its README. QEMU TCG's own docs describe translation blocks and invalidation, not speed.

### 1.5 What they say they cannot do

Digitalis (`docs/unsupported-opcodes.md`, verified 2026-12-12 against a generated 48,032-encoding corpus):

- Lite covers 45,177 encodings (94.1%), heavy 44,366 (92.4%); 138 mnemonics have no lite coverage, 157 no heavy coverage.
- SVE/SVE2, SME, FP8/FAMINMAX/LUT are not decoded at all and land in `Undefined()` → guest SIGILL. BTI is a NOP, so control-flow integrity is not enforced.
- Interpreter-only (correct but 10–100x slower per instance, and a region containing one can never gear up): SHA-512/SM3/SM4/EOR3/BCAX/RAX1/XAR, MTE tag ops, MRS/MSR outside the modelled set, `FRECPE`/`FRSQRTE` (deliberately, for bit-exact Arm estimates), RCW* and FP atomics, several AdvSIMD forms.
- Heavy-only gaps: 60 mnemonics translate in lite but bail in heavy, so hot regions containing them stay at first gear (`FCVTN`, `URSHL` vector, `MRS`/`MSR`, `SQSHL`, `FCVTNS`, `FCMLA`).
- `.2D`/64-bit-lane forms bail because the emulator baseline host lacks AVX-512.
- Release notes' stated known limitations: residual crashes from anti-emulator self-protection and GMS gaps, "documented, not worked around"; one unexplained lite-tier regression on three SIMD workloads (+45%, +35%, +21%) that two candidate commits did not explain.
- Issue tracker (all 5 closed): prebuilts were the top ask and are now answered with a Docker-built binary-only bundle; issue #3 is the important one — JIT code allocation exhaustion below 2 GB (`mmap(4 MiB, MAP_32BIT)` → ENOMEM) caused frame drops in Infinity Nikki, with Berberis's JIT taking 364.5 MB of the 1–2 GiB window.

teto's own README says compatibility is experimental and that passing tests and app launches do not establish architectural correctness. Its four open issues are all real apps:

- #1 Fennec: proxy crash ("BAD proxy PRE-EXTRACT") then SIGSEGV for complex native code.
- #2 Onmyoji (Tencent): `SIGSEGV_ACCERR` on instruction fetch inside the `memfd:exec` translation region, consistent with anti-tamper code patching; the report notes guest `PROT_EXEC` is mapped to host `PROT_READ`, guest `mprotect` is forwarded, and only `libc.so` mappings are protected from the guest, so the translation region itself is reachable by the app.
- #4 BanG Dream: an anti-tamper probe jumping to a non-executable address kills the whole Unity process because `berberis_HandleNoExec` re-raises SIGSEGV into the guest; the reporter patched the shipped `.so` to exit only the faulting thread and the app then ran.
- #6 MAP_32BIT exhaustion: `FindRecoveryCode` constructs the cold code pool during signal recovery and aborts on ENOMEM, and `MakeTrampolineCallable` installs `0x0` when the default pool fills, producing SIGSEGV at `ip 0`; two-commit fork fixes and a 36:50 crash-free run are reported.

**What this adds up to:** the open ARM64→x86_64 engines are correct on most code and lose on (a) address-space layout under real workloads, (b) apps that inspect or modify their own code pages, and (c) instruction coverage classes that no shipping app is supposed to reach.

---

## Part 2 — The reverse direction: box64, FEX, Rosetta

### 2.1 box64

- **Translation.** Block-based DynaRec for Arm, RISC-V and LoongArch; README claims 5–10x over the interpreter alone. `BOX64_DYNAREC_BIGBLOCK` controls block size and overlap (0 for JIT/Unity-like code, 2 default, 3 for Wine), `BOX64_DYNAREC_FORWARD` allows forward-jump extension up to 1024 bytes. Translated blocks persist across runs in DynaCache (on by default, compressed, up to 2 GB). The "twist" is library wrapping: guest calls into libc/GL/Vulkan/SDL are routed to the host's native libraries, which is why graphics-heavy work is nearly free and CPU-bound work is not.
- **Indirect branches.** `BOX64_DYNAREC_CALLRET`: 0 uses a jump table for CALL/RET, 1 skips the table when possible, 2 (default) also handles return into a dirty/modified block, 3 tracks block use so blocks are not reclaimed in use. So indirect transfer is a jump table plus a native call/return fast path, with explicit correctness handling for the return-into-modified-code case.
- **Self-modifying code.** Guest code pages are write-protected; a write faults, `signals.c` finds the block, marks it dirty/always-test (or "Auto-SMC" when the write lands inside a block), and execution leaves the block. `BOX64_DYNAREC_DIRTY=2` flags hot pages NEVERCLEAN and tests blocks instead of protecting, with the documented cost that "some SMC case might not be trapped". `BOX64_DYNAREC_NOHOTPAGE` turns hot-page detection off.
- **Memory model.** `BOX64_DYNAREC_STRONGMEM` exists because x86 TSO must be emulated on ARM; deferred flags (`BOX64_DYNAREC_DF`), `ALIGNED_ATOMICS`, fast-NaN and fast-round options are all about x86 semantics.
- **Speed.** ptitSeb's 2021 OpenArena benchmark: 26.5 vs 31.3 fps for 64-bit (≈85% of native), 26.1 vs 31.9 for 32-bit (≈80%); CPU-intensive tasks around 50% of native, graphics-bound near 100% because of library wrapping. There is a EuroSys 2026 paper, "Practical and Efficient x86-64 Emulation on RISC-V" (DOI 10.1145/3767295.3803574).
- **Limits it states.** 64-bit host libraries required (it translates function calls into them); 32-bit needs box86 or the experimental box32; Unity/Java/Mono apps need per-app settings (`BIGBLOCK=0`, `STRONGMEM=1`); compatibility is tracked as an external list (box86.org/app).

### 2.2 FEX-Emu

- **Translation.** x86/x86-64 frontend (`Frontend.cpp` builds instruction and block metadata and does multiblock fusion within a forward window) → `OpcodeDispatcher` → FEX IR (explicitly modelled on arm64) → IR passes (register allocation, redundant-flag elimination, validation) → arm64 "splatter" backend. LookupCache maps guest RIP to translated blocks for the dispatcher; ThunkLibs forward GL/Vulkan/SDL/EGL/VDSO/wayland/drm calls to host libraries.
- **Indirect branches.** `LookupCache` block lookup in the dispatcher; multiblock fuses branch targets inside a bounded range so a hot branch can stay in the same fragment. **Inference:** like Berberis, this is a global lookup table rather than per-site inline caching.
- **Self-modifying code.** A first-class subsystem: `ConfigSMCChecks` = NONE / MTRACK / FULL, `SyscallsSMCTracking.cpp` for Linux, `InvalidationTracker` for Windows, plus explicit inline-SMC handling in the ARM64EC and WOW64 modules (reconstruct context before the write, single-step it, reduce to regular SMC). mprotect-based write tracking is the mechanism.
- **Memory model.** The stated biggest cost. The maintainer's own answer (discussion #5349, March 2026): average impact around 10–30% slower than native, best cases faster than native, worst cases single-digit percentages of native; the dominant cost is emulating x86's memory model, with one example of a game at 16 fps that reaches >140 fps when memory-model emulation is removed. FEX also documents unaligned-access cliffs (up to 816x worse store bandwidth on write-combined memory, games under 1 fps) and hardware errata that erase atomics advantages.
- **Speed claims.** FEXCore's stated goal is "25%–50% lower performance than native" as a desired target, not a measurement. Release posts claim 2–12% from a batch of optimizations (2406); Phoronix measured FEX 2508 at ~38% higher average FPS in Cyberpunk 2077 and ~30% in Doom. An experimental code cache exists to cut stutter.
- **Limits it states.** Userspace only; not desired: kernel space, CPL0-2, real mode, IRQs, cycle accuracy. Code cache is experimental. Thunk coverage is a fixed list of libraries. The programming-concerns doc is mostly about the allocator conflict caused by running 32-bit guests in the same address space.

### 2.3 Rosetta 2 (closed, for the shape of the mature case)

Apple's current documentation: Rosetta translates a whole process, cannot mix arm64 and x86_64 code in one process, cannot translate kernel extensions or apps that virtualize x86_64 platforms, translates AVX and AVX2 but not AVX-512, and is ahead-of-time (it translates the executable, then launches the translated one). Measured at ~78–79% of native on Geekbench at launch, with SPEC ratios from ~50% (gcc_r) to above 90% on memory-heavy workloads. The important 2026 fact: Apple says Rosetta is available through macOS 27, after which only a subset remains for older unmaintained games.

### 2.4 Windows on Arm, for demand

Microsoft's documentation: Prism (Windows 11 24H2) JIT-compiles blocks of x86 to Arm64, and a service caches translated blocks per module so other apps benefit on first launch; emulation is user-mode only and drivers must be Arm64. Microsoft's claim reported at launch was parity with Rosetta 2 and 2x the previous generation.

---

## Part 3 — Why arm64→x86_64 is thin while x86→arm64 is crowded

**1. Demand is created by transitions, and only one direction had one.** Apple Silicon (2020) forced every x86 Mac app through translation, and Apple shipped Rosetta as a transition tool with an end date. Windows on Arm did the same for x86 apps (x64 emulation, then Prism in 2024). ARM servers and ARM handhelds (Valve's Steam Frame, per the XDA piece) add Linux-side demand. Nothing comparable forced ARM code onto x86: x86 hosts run ARM code for development emulation, Android-on-Linux (Waydroid, Droidloom), and legacy ChromeOS. The volumes are not close.

**2. The x86 Android case is served by a closed binary that ships with the platform.** Google's reply in issue 527110903 states that an arm64→x86_64 Berberis-based translator already ships in binary form in the Android Studio emulator, that the CPU-emulation modules are intentionally closed-source with no plans to open them, and that AOSP will not take external patches for arm64 CPU emulation. Before that, Intel's libhoudini filled the role (nb-qemu's README calls it the only former user of NativeBridge). So an open engine is not entering an empty market; it is entering a market where the incumbent is free, vendor-maintained, and faster. OpenBook's CoreMark numbers put the best open engine at ~65% of the closed one.

**3. The technical tax in this direction is lower, which makes the thinness a demand story rather than a difficulty story.** The single biggest cost FEX reports is emulating x86's strong memory model on a weak host. Translating an ARM64 guest onto an x86_64 host does not pay it: the host's ordering is stronger than the guest's, so no fences or half-barriers are needed. Neither Digitalis nor teto has any memory-model emulation subsystem, and nothing in their docs suggests one is planned. What this direction pays instead is: register scarcity (31 guest GPRs into 16 host, which is why Digitalis keeps a six-register scratch reserve and spills through ThreadState), flag-model conversion (NZCV packed from LAHF/SETO per flag-setting instruction), NEON→SSE/AVX coverage gaps (and an emulator baseline without AVX-512, so `.2D` forms bail), and address-space constraints on the host side (a 512 KB exec region, and a 2 GB MAP_32BIT window shared with ART). **Inference:** none of those is conceptually harder than TSO emulation plus x87 plus AVX; they are grinding coverage work.

**4. Maturity gap, measured in artefacts.** box64 has a 2021 benchmark post, a 2026 EuroSys paper, a public game compatibility list and per-app tuning culture. FEX has release-engineering, a wiki, a public discussion where the maintainer answers performance questions with numbers, and Phoronix coverage. Digitalis is eight months old (created 2026-04-04) with one dominant contributor; teto is three months old (created 2026-09-09) and its issue tracker is where real apps fail. Digitalis's own docs are unusually rigorous for the age (IQR gating, vs-native denominator, generated coverage table with a CI gate), which is the strongest sign of engineering discipline in the set — but the project is young.

**5. Opportunity or warning.** Both, and the warning is specific:

- *Opportunity:* there is no permissively licensed, general-purpose ARM64→x86_64 engine that anyone can embed, audit or port. The only production one is closed and bound to an emulator image, and it is a translation of Google's own internal work. The Android x86 surface (emulators, VMs, Waydroid, Droidloom, CI farms) is real, and every one of those needs it.
- *Warning 1 — the incumbent is free.* You are competing with a binary that comes with the platform, is maintained by the vendor, and is faster than the open alternative on the one cross-check that exists.
- *Warning 2 — the walls are structural, not bugs.* Two independent projects hit MAP_32BIT/exec-region exhaustion, and both had to invent Android-specific memory-reservation behaviour. The 32-bit address window is an AOSP constraint, not an engine bug.
- *Warning 3 — apps fight back.* Four of teto's six issues are anti-tamper or anti-emulator code; Digitalis's release notes list anti-emulator self-protection as a documented, unworked-around limitation. Compatibility is a per-app campaign, not a coverage percentage.
- *Warning 4 — transition tools get withdrawn.* Rosetta's end date is the clearest evidence that this class of software is funded by migrations and de-funded when migrations end. ARM→x86 has no migration behind it, so its demand is the durable-but-small kind (development, testing, legacy), not the tidal kind.

---

## Part 4 — Where a general-purpose engine differs, in both directions

Grounding: Barzek's own README (github.com/omarabdhkem/Barzek) states the design: a Rust engine with an AArch64 decoder, a reference interpreter, an x86_64 translator, W^X executable memory and a persistent SHA-256-keyed code cache, with no Android concepts in the core; `proxy-bridge` implements `NativeBridgeItf` as one consumer; it explicitly is not an emulator or a complete JIT and cannot run Android apps.

**What being general costs, in the terms these projects set:**

1. **You own what AOSP hands over.** Digitalis gets the guest's libc, linker, 43 system libs and 21 proxy libs from the tree it builds in; the guest vDSO comes from Berberis; `debuggerd` guest register reading comes from `guest_state_accessor`. A general engine ships none of that and must either build a guest userland or define its own boundary (Barzek's current answer: a private guest memory image, no host pointers, no calls back to host).
2. **You own the loader surface.** TLS, constructors, JNI: Digitalis inherits the loader from bionic plus its guest loader. Barzek has landed relocations (v1.1 M1, `d70652b`) and symbol binding (v1.1 M2, `41db9b1`) - `ROADMAP.md` records both as landed and the README no longer lists them as absent - and the rest of the surface is still that work.
3. **You own the syscall layer.** Digitalis maps ARM64 syscall numbers to x86_64 and keeps a long list of bionic quirks (futex BSS workaround, BSS partial-page zeroing, fdsan-safe close/dup3, F_SETPIPE_SZ passthrough). box64 and FEX do the same for Linux, each with their own bug tail.
4. **You own the address-space layout.** The MAP_32BIT and exec-region problems both AOSP-bound projects hit are not solved by being general; they are replaced by your own layout problem, which is what box64's `custommem.c` and FEX's allocator doc are.
5. **You lose the test corpus.** Digitalis runs 3,700+ host tests plus a differential fuzzer against the interpreter, 159 sample apps and a prebuilt-app stability gate. A new engine starts with a synthetic corpus (Barzek: 256 instruction sequences per run adjudicated against qemu-aarch64, 1M-step budget, ~194 gate tests per the project's own tracking).

**What it buys:**

1. **No AOSP coupling.** Digitalis pins to `android16-qpr2-release`; teto's binaries load only in the matching Android base build. A general engine targets an ABI, not a tree.
2. **A library, not a partition.** FEX is a library with an API; box64 has WowBox64 and Box64EC variants of the same engine; Barzek is a Rust crate with an integration on top. That is what lets an engine serve Wine/Proton, a handheld, a CI farm, or an Android bridge from one codebase.
3. **Freedom over the pipeline.** AOT and persistent caches are natural when you are not inside ART's process: box64's DynaCache is on by default, FEX has an experimental code cache and an offline-compilation goal, Barzek keys a persistent cache on the input ELF's SHA-256. Digitalis has none of these; its cache is per-process and per-address.
4. **A defensible correctness story.** Barzek's explicit-refusal rule (an unsupported instruction is a named error, never a partial translation or silent fallback) and its qemu oracle are stronger correctness statements than anything in Digitalis's docs, which rely on coverage percentages and app tests.
5. **Licensing and distribution freedom.** No Google OWNERS file, no artifact allowlist, no dependence on a closed component that will not take patches.

**Where they are ahead of us, plainly:**

- Coverage and reach: 94.1% of a 48,032-encoding corpus in the JIT, real shipping apps, 21 proxy libraries, a guest loader with namespaces and vDSO. Barzek's supported set is integer arithmetic, branches, loads/stores and ADRP, with no FP, NEON, atomics, syscalls or exceptions, six integer arguments, and no ART integration.
- Measured performance on real code: Digitalis publishes % of native per workload (1.3x–4.4x native time on CPU-bound kernels, ~65% of native on standalone bcrypt) and an independent CoreMark cross-check. Barzek's only published number is one synthetic array sum at 13.29x native (3.31 µs vs 0.25 µs), which is a different workload and not comparable — and `docs/AUTONOMY.md` (line 170, lines 206 to 210) records that it is not a translation number and should never be quoted as a speedup.
- Android integration depth: NativeBridge v8, paired namespaces, signal routing, debuggerd, binfmt_misc, product image. Barzek's `docs/NATIVE_BRIDGE_CONTRACT.md` says the namespace callbacks are stubs today, in the text at line 40 and in the field table at lines 78 to 84 (the Android-verification note in the project's tracker says a real app library load stops before translation).
- Ecosystem position: Digitalis has an adopter (OpenBook ships it in two products with an app-compat matrix). teto has a distro (Droidloom) shipping it.

**Where we are ahead, plainly:**

- Refusal semantics and oracle-based verification.
- Persistent, content-addressed code cache.
- No AOSP dependency, so the engine can be used where AOSP will never go.
- W^X discipline stated as a design property rather than an inherited one.

---

## Part 5 — What a reader of both would conclude

1. **Digitalis and teto are one project twice.** teto is a downstream fork of Digitalis with app-compat and Android-memory fixes; both sit on Google's Berberis. Reading both is reading one architecture plus a bug list.
2. **The architecture is Google's, not the community's.** Two-gear JIT, translation cache, proxy libraries, NativeBridge plumbing and the RISC-V backend are upstream. Digitalis's contribution is the ARM64 backend and the Android productisation, which is a large contribution and not an architectural one.
3. **The open work is real but young, and it is chasing a closed incumbent that ships free and is faster.**
4. **The thin direction is thin for demand reasons, not difficulty reasons.** The memory-model tax that dominates x86-on-ARM is absent in ARM-on-x86. What replaces it is register scarcity, flag conversion, SIMD coverage and a 32-bit address window.
5. **Empty is not the same as open.** The field looks empty because the only production engine is closed, platform-bound and unwilling to take patches. That is a moat, and moats cut both ways.
