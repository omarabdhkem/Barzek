# Where the speed goes, technique by technique

A ranked account of what separates a 13.29x translator from a 1.4x one, with the measured contributions the engines publish, what the Berberis tiering does and does not contain, and what would close the gap. Inference is labelled as inference; every number is attached to the thing it was measured on.

## Headline

1. **The 13.29x is not a measurement of the three-tier design.** Barzek v1.0.0 has no register allocation (roadmap milestone M6, "not started"), no guest-to-host address map (indirect branches `BR`/`BLR` are refused), and materialises NZCV into a frame byte on every flag-setting instruction. The published table has two rows, interpreter and translator, not three tiers. So the number measures a whole-function translator that keeps all guest state in memory, not the engine the tiering describes.
2. **The baseline was checked, and it is not a vectorised one.** 0.2493 us for 1024 u64 additions is 0.243 ns per element, about 0.75 cycles at 3 GHz, which is fast enough to ask the question. The question has been answered: the `-O2` reference disassembles to a scalar dependent-add loop with no SSE or AVX instruction in it, and the paragraph below records how. What is still unknown is the compiler the published run used, not the shape of the loop.
3. **Register allocation is the single change that moves it most**, by a wide margin over everything else on the list. The rest of the queue is real but is worth single digits to tens of percent on this fixture, and matters mostly on code the fixture does not contain.

**Checked: the `-O2` reference is not vectorised.** Run on this host - Ubuntu 22.04, x86_64, gcc 11.4.0 - over the artifact `crates/translation-core/benches/backend_comparison_reference.c` compiled with `gcc -O2 -c`, disassembled with `objdump -d`: the reference loop disassembles to a scalar dependent chain - `add (%rdi),%rax`, a pointer increment, a compare and a branch - with no SSE or AVX instruction in it, and building it with `-fno-tree-vectorize` produces byte-identical code. Its measured cost there is 0.258 to 0.262 ns per element, which is what that scalar loop costs and what the published 0.243 ns per element describes: about one cycle per element on a faster core. A vectorised build does exist and runs at 0.135 ns per element, so a vectorised baseline would put the ratio near 24x rather than 13.29x; the published figure is not that. The limit on this check is the compiler: gcc 12 and later enable `-ftree-vectorize` at `-O2`, the published run used a CI image whose gcc version is not recorded in the table, and the certain check is one line in that job - disassemble the reference it builds.

The 13.29x is quoted in this document only to be taken apart. `docs/AUTONOMY.md` (line 170 and lines 206 to 210) states the rule this document works under: it is not a translation number, and it should never be quoted as a speedup.

## 1. What the fast engines measure, technique by technique

All figures below are the source's own, on the workload named in the same row.

| Technique | Measured contribution | Measured on | Source |
|---|---|---|---|
| Region formation, single pass, no optimisation | 15x to 104x over an interpreter | Digitalis benchmark table, 23 workloads | Digitalis `docs/benchmark-results.md` |
| Region/trace merging across blocks | +71% (libquantum), +21% (calculix), +17% (astar), +11.9% (soplex), within +-3% on most of SPEC2006 | SPEC2006, HQEMU trace merging | HQEMU, IIS Sinica TR |
| Region formation on already-native code | +7.37% average over `+O2` native | SPECint95, Dynamo | HPL-1999-78 |
| Block chaining (fragment linking) | "order of magnitude slowdown" when linking is disabled | Dynamo fragment cache | Dynamo talk, HPL-1999-78 s.9 |
| Direct block chaining and indirect branch chaining in QEMU TCG | +9.86% harmonic mean, peak +25% (FP_EMULATION) for all three patches; indirect branches alone +6.65%, jmp-cache inlining +5.82% | SPECint06 and NBench, QEMU 2.10 series | qemu-devel patch 00/10, Apr 2017 |
| Register allocation, lite to optimising tier | 1.1x to 4.5x, median about 1.4x; 0.96x on branchy code (yoga) and 0.98x on bcrypt | Digitalis lite vs two-gear, same table | Digitalis `docs/benchmark-results.md` |
| Register pressure handled by spilling instead of failing the region | 70,246 lite translation failures to 707 (-99%); bcrypt hashpw -16%, secp256k1 sign -11%, pcre2 match -10% | 14-app sweep, Digitalis lite | Digitalis release notes 2026-08-14 |
| Optimising tier (SSA + LLVM) versus fast TCG | QEMU 6.0x/8.4x native becomes HQEMU 2.5x/2.1x: 2.4x and 4x speedup | SPEC2006 CINT/CFP, x86 to x86-64 | HQEMU paper |
| Flag handling kept in host condition codes | Release that made x86 SF/ZF/CF/OF resident in ARM NZCV: Geekbench +17.6%, Bytemark up to +60%, some CPU-bound games above 2x FPS | x86 guest on ARM, release-level | FEX-2312 release post |
| Flag work, carry flag and address modes | "upwards of 10% faster since the last release" | games and benchmarks, release-level | FEX-2409 release post |
| Indirect branch caching | Each guest indirect branch costs about 10 host instructions; a full-address map plus exception-assisted checking brings it to 1 to 2. SPEC2006: -4.2% instructions, +3.9% performance average, +19.4% peak | SPEC2006 | Tiaozhuan, TACO 2025 |
| Coverage of the fast tier as a gate to the slow one | Adding lite lowerings for FP across-lane reductions: Geekbench 6 single 369 to 455 (+23%), multi 1138 to 1388 (+22%), one workload 25 to 522 | Geekbench 6.7.1, translator the only change | Digitalis release notes 2026-08-14 |
| Instruction inflation as the predictor | QEMU on RISC-V to LoongArch: more than 10x slowdown at 15x dynamic instruction inflation. Rosetta 2 sits near 1.0 inflation; ExaGear above 1 | SPEC CPU 2017 | Deflater, TACO 2024; ChinaSys 2024 talk |
| Whole-process AOT plus everything else | 76.1% single and 78.1% multi of native on Geekbench 5; 78-79% of native is the commonly quoted figure | Rosetta 2 on M1 Pro | Geekbench browser compare 12051574 vs 12052296 |
| Persistent code cache | No published figure. On by default in box64; a startup and translation-amortisation win, not a steady-state one | box64 DynaCache | box64 `docs/USAGE.md` |
| Memory model emulation | 16 fps to over 140 fps with TSO emulation disabled | one game, FEX on ARM | fex-emu.com, "The scourge of x86 emulation" |

Two calibration rows that matter more than any single technique, because they are the only mature-engine numbers on pure compute:

- box64 on `7z`, chosen by its author as the worst case (pure integer, no library calls, little SIMD): 38% to 45% of native on five ARM boards, that is 2.2x to 2.6x native time.
- box64 on `dav1d` (hand-written SSSE3 against a 1:1 opcode mapping): 21% to 32% of native, that is 3.1x to 4.8x.
- Same suite, `glmark2` (almost all library calls): about 100% of native. `openarena`: about 85%.

So a mature dynarec lands at 2.2x to 2.6x on pure integer work in the direction where the guest has fewer registers than the host. That is the honest band for a compute microbenchmark, and 13.29x is five to six times outside it.

## 2. What the Berberis tiering has, and what it does not

The tiering is upstream Berberis, not Digitalis. Digitalis inherits it and adds an ARM64 frontend. Against the list in the question:

**Has:**

- **Region formation, single pass, with a fixed end rule.** A region ends at an unconditional branch or a call, at a backward conditional branch, or at an SVC. A forward conditional branch does not end it: the taken path is emitted as an exit and compilation continues on the fall-through. That is a small superblock, not a trace.
- **Block chaining and direct dispatch.** Indirect branches and region exits go through one global translation cache keyed by guest PC, with lock-free reads, and generated code can jump straight to the next region's host code instead of returning to the dispatcher.
- **Register allocation, with a hard cap.** The lite allocator keeps a fixed six-register temp reserve out of a 13-register pool, so permanent guest-register mappings cap at seven. Beyond that, guest registers are spilled through `ThreadState` and translation continues to the region's natural end. The heavy tier does SSA machine IR, global linear-scan allocation and loop hoisting, and gears up at 1000 invocations for regions of 20 or more instructions.
- **Self-modifying code by notification**, not by trapping: `IC IVAU` invalidates a guest range and the lite tier ends its region so the interpreter performs it.

**Does not have:**

- **Loop closing.** A backward conditional branch ends the region, so every loop iteration re-enters through the cache lookup and the region prologue. There is no trace or superblock that carries a mapping across a back edge.
- **Per-site inline caching of indirect branches.** One global table, no monomorphic or polymorphic site cache. Every indirect call pays a lookup.
- **Register residency across regions.** A region prologue reloads its mapped guest registers from `ThreadState`; the mapping does not survive a region boundary, which is exactly the transition cost HQEMU measured at +71% on libquantum when it merged the two traces.
- **A persistent or ahead-of-time code cache.** The translation cache is in-memory per process. Nothing in the design writes translations to disk. (Barzek already has this and Digitalis does not; it is the one item on the list where Barzek is ahead, and it is worth startup time, not steady state.)
- **A documented flag elimination pass.** In this direction it is not needed the way FEX needs it, but not because the flags map cleanly. ARM64's C on a subtraction is the inverse of x86's CF, so a translator that materialises the flags has to invert the carry on every subtracting S-form, and N, Z and V each need their own care. What makes a full elimination pass unnecessary is narrower: ARM64 sets NZCV only on the S-forms, so the flags are live only where the guest asks for them, and a single-pass translator can write the byte and move on. There is no evidence of cross-region flag reasoning, and the design does not claim any.
- **Any memory-model subsystem.** Correct for this direction, and the reason FEX's dominant cost does not appear here at all.

**And why none of this moves the published number:** the published 13.29x was produced by Barzek's own translator, which has no tiering at all - one translator, no counters, no second stage - so a rule in Berberis's design cannot affect it either way. For completeness, the gear-up rule would not have fired on the fixture even if it were implemented here: a five-instruction loop body cannot form a region of 20 or more instructions, so the array sum would never reach the second gear no matter how many times it ran.

## 3. What pays in this direction, and what is a trap

The question's premise needs one correction, because it decides the ranking. This direction is **not** a guest with a fixed allocation on a host with registers to spare. ARM64 has 31 general registers; x86_64 has 15 allocatable ones, and 16 XMM against 32 NEON (32 only with AVX-512, which the emulator baseline lacks). The host is register-poor. What is true is that the engine currently uses **zero** host registers, so the first seven to ten are pure profit and the allocator's job is to choose which seven, then stop. Register allocation here saturates early rather than scaling.

Ranked by gain on this engine per unit of cost:

1. **Register allocation in the first tier.** Removes most of the memory traffic and, more importantly, breaks the store-to-load round trip on loop-carried values. Cost: moderate. Barzek already decodes the whole function in two passes, so per-block liveness is available without restructuring.

   *Corrected 27 December 2026.* This row predicted the array sum going from 13.29x to
   roughly 3x to 3.5x. That prediction is withdrawn. It was an estimate about how much
   per-block overhead could be removed, not a rung anyone measured, and the stream says
   the overhead is not where it put it: on the pinned corpus the emitted stream at
   `ebf8818` is 70.4% exit-path register-file writeback, and removing that duplication
   entirely (#174, head `f39cca9`) cut the stream by 53.2% with no measurable speed
   change in the benchmark that pull request records.

   Two things replace it. The tier: the technique this row names - a fixed mapping of a
   few registers inside a block with the rest spilled - is first-tier work, which is
   what Digitalis's lite allocator already does; the second tier's allocation is SSA,
   global linear scan and loop hoisting, which is row 5 below and a different
   investment. The number: the only measured figure in this family for what an
   allocation tier buys is 1.0x to 1.6x, lite to second gear (`docs/AUTONOMY.md`, "The
   first moves", item 4), and it is quoted here as the bound on the optimising tier,
   not as a prediction for this engine's first tier. The ranking among first-tier moves
   is unchanged.
2. **Block chaining and the guest-to-host map.** Near zero on this fixture (the loop is a local jump inside one function), large on real code: Dynamo reports an order of magnitude without linking, and QEMU's chaining patches are still worth 6% to 10% on top of an already chained TCG. Cost: high, and it is the same missing piece that makes `BR`/`BLR` unsupported today, so it buys coverage as well as speed.
3. **Flag residency.** Small on this fixture, because the loop branches on `CBZ`/`CBNZ` and a wrapping `ADD`, not on NZCV. Moderate on real integer code. Cost: low to moderate, but it breaks Barzek's "one representation" invariant and the differential harness that depends on it, so the test strategy changes with it.
4. **Region formation beyond basic blocks (loop closing, superblocks).** Worth the region prologue and epilogue per iteration, which register allocation already shrinks. Marginal gain drops sharply once state is register-resident. Cost: moderate.
5. **Optimising tier.** 1.1x to 4.5x over the first tier, median about 1.4x, and 0.96x on branchy code. Cost: high, plus translation time (HQEMU: under 1% of runtime on most of SPEC2006, 25% on gcc). Wrong next investment for this engine, and it cannot move the published number.
6. **Indirect branch inline caching.** +3.9% average, up to +19.4%, and only after chaining exists. Cost: moderate.
7. **Persistent or AOT cache.** Steady-state zero. Worth startup and first-run latency only.

**Traps, because the measurement came from other hardware or the other direction:**

- **Memory model emulation.** FEX's single biggest cost (16 fps to 140 fps with TSO off) does not exist here. Any ranking that puts it first was measured on x86 guests on ARM.
- **Flag elimination percentages from x86 guests.** x86 sets flags on nearly every ALU operation and has partial-flag and AF/PF semantics; ARM64 sets them only when asked and maps cleanly. Importing FEX's 17.6% or 60% to an ARM64 guest overstates it, probably by most of the number.
- **Trace formation numbers from 1999 and 2000.** Dynamo's wins were measured on in-order PA-RISC with small caches, against an interpreter exit path. On an out-of-order core with a uop cache and a good indirect predictor, the same transformation is worth single digits over an already-linked baseline: Dynamo itself only beat native by 7.37%.
- **Register-allocation wins measured where the host had more registers than the guest.** That is the x86-on-ARM direction, 16 guest registers into 31 host registers. Here it is 31 into 15, so the win is large against zero but flattens fast. Digitalis caps at seven and reaches 1.35x on bcrypt; a tenth register would not add much.
- **AOT and persistent caches sold as speed.** Rosetta's 78% is AOT plus runtime plus allocation plus linking; the AOT part buys first-run latency, and a steady-state microbenchmark gains nothing from it.
- **AVX-512-dependent lowering.** Digitalis notes the `.2D` forms need AVX-512, which the emulator baseline lacks. Optimisations that assume it do not exist on the target.
- **Cache size assumptions.** Berberis's own JIT allocation exhaustion (364 MB of a 1 to 2 GiB window shared with ART) is a hard limit on how much translated code can exist, which constrains any plan that grows regions or keeps a persistent cache.

## 4. What the 13.29x most likely consists of

Inference from the published design and the fixture, not a measurement of the engine.

The fixture sums 1024 u64 with post-index loads and `CBZ`/`CBNZ` branches. Native: 0.2493 us, 0.243 ns per element, about 0.75 cycles at 3 GHz. Translated: 3.314 us, 3.24 ns per element, about 10 cycles. So the loop costs about 9 extra cycles per iteration.

What a translator with no register allocation emits for that body, per element, is roughly: load the base register from the frame, load the data from guest memory, store the destination into the frame, add and store the post-index writeback; load two operands and store the sum; load the counter, subtract, store it; load the counter again and test it. That is about 15 host instructions, of which 7 are loads and 4 are stores, for four or five guest instructions.

Eleven memory operations per iteration against one in native, on a core with two load ports and one store port, is at least four cycles of pure port pressure, and three loop-carried values (base, counter, sum) each round-trip through store-to-load forwarding at four to five cycles. Ten cycles per iteration falls straight out of that arithmetic. So:

- **Most of the gap is the guest register file living in memory**, both as port pressure and as a forwarding round trip on every loop-carried value.
- **A smaller part is instruction inflation**: address generation, no three-operand forms for some operations, redundant moves.
- **A small part is the branch path**: the counter is tested from memory, and any flag-setting instruction writes and reads the NZCV byte.
- **Dispatch is not in the number.** The loop is a local jump inside one function, so the array sum pays no translation-cache lookup per iteration. Whatever chaining is worth, it is invisible in this figure.

One diagnostic supports the split. Barzek's translator is only 1.84x faster than its own interpreter (24.47x against 13.29x). Digitalis's first tier is 15x to 104x faster than its interpreter on the same 23 workloads. A translator that beats its interpreter by less than 2x is still paying per-instruction interpreter costs, which is what memory-resident state and materialised flags look like.

### The single change that moves it most

**Keep guest registers in host registers inside a block, with the rest spilled to the frame, and stop re-loading them per instruction.** Everything else on the list is smaller on this fixture, and the largest of the rest (chaining) is structurally invisible to it. The array-sum loop fits in seven mapped registers (base, index, sum, limit, plus three temps) - seven is **Digitalis's cap**, the number its allocator settled on, not a measurement of this engine. This engine's own practical pin is six, because the memory helpers are reached with `call *%r11` under System V and a pinned guest register has to live in rbx, rbp or r12-r15. The effect is not predicted here as a ratio: what the tiering measurements give is 1.0x to 1.6x for a further allocation tier, and the shape measurement in `docs/ROADMAP.md`'s M6 section is why this page does not promise more.

### The measurement that would confirm it

1. Confirm the baseline on the compiler the published run used. The disassembly is done (see the note under Headline): the reference is a scalar dependent chain, so the ratio is not measuring a vectorised baseline. What remains is the version: gcc 12 and later vectorise at `-O2`, the CI image's gcc is not recorded in the table, and the certain fix is one line in that job, either recording the version or building the reference with `-fno-tree-vectorize`.
2. `perf stat` retired instructions and L1 data accesses per element, translated against native. The prediction is 15 to 20 host instructions and 11 memory operations per element translated, against 4 to 5 and 1 to 2 native. That single ratio settles whether the gap is inflation or state traffic.
3. A register-only variant of the fixture, with the array held in registers and no guest memory traffic. If the ratio stays near 10x, the cost is inflation; if it collapses, it is state traffic.
4. An ablation, not an argument: a fixed mapping of eight guest registers behind a flag, same fixture, same host, before and after. Eight is **the ablation's own size** and it is above this engine's practical pin of six; it was not chosen for that reason, since it predates this discussion, so the run measures the shape of the ceiling rather than what M6 would ship. Read it against the 1.0x to 1.6x band rather than against a predicted ratio, and read it on a real workload as well as this fixture: the shape change in `docs/ROADMAP.md`'s M6 section moved the stream by 53.2% on the fixture and moved nothing measurable in time, so a fixture-only ablation cannot rank anything.
5. The same fixture at 100x the trip count and with a 25-instruction body, to separate per-block fixed cost from per-instruction cost. A large drop with the larger body means per-block overhead; no drop means code quality.
6. Two of Digitalis's own rows, bcrypt and zstd, run through Barzek on the same host. That turns 13.29x against 1.4x into two comparable numbers, and it is the only way the published figure becomes comparable to anything.

Method note on the baseline: 0.25 us is close to timer and cache-warm noise, the native reference moved 1.5x between two of the project's own hosts, and a ratio built on 250 ns does not travel. A 1M-element fixture reported as cycles per element would survive review; 1024 elements reported as a ratio will not.

## 5. Sources

- Digitalis, `docs/benchmark-results.md` (run 20261019-230410, 162 records, 23 workloads, four modes): https://github.com/DigitalisX64/digitalis/blob/android16/docs/benchmark-results.md
- Digitalis, `docs/how-it-works.md` (tiering, region end rules, six-register temp reserve of a 13-register pool, cap of seven guest mappings, direct dispatch through the translation cache, heavy tier gear-up): https://github.com/DigitalisX64/digitalis/blob/android16/docs/how-it-works.md
- Digitalis release notes 2026-08-14 (lite coverage, +23% Geekbench; spill instead of region failure, 70,246 to 707; Geekbench 456 against native 2,511): https://github.com/DigitalisX64/digitalis/blob/android16/docs/RELEASE_NOTES.md
- Digitalis release notes 2026-08-16 (interpreter tail, +16% Geekbench) and 2026-10-20 (heavy tier, 108x interpreter on sgemm-256), same file.
- Berberis upstream: https://android.googlesource.com/platform/frameworks/libs/binary_translation/
- Barzek `README.md`, `docs/TRANSLATION_MODEL.md`, `docs/BENCHMARKS.md`, `docs/ROADMAP.md`: https://github.com/omarabdhkem/Barzek
- HQEMU (Hong et al., IIS Sinica): QEMU 6.0x/8.4x native to 2.5x/2.1x, trace merging +71% on libquantum, translation time under 1% except gcc: https://www.iis.sinica.edu.tw/papers/dyhong/18239-F.pdf
- Dynamo (Bala, Duesterwald, Banerjia), HPL-1999-78: average 7.37% over `+O2`, fragment linking section: https://shiftleft.com/mirrors/www.hpl.hp.com/techreports/1999/HPL-1999-78.pdf
- QEMU TCG 2.10 patch series with per-patch measurements: https://lore-kernel.gnuweeb.org/qemu-devel/20170413014646.GA1474@flamenco/T/
- FEX-2312 (flags resident in host NZCV, Geekbench +17.6%, Bytemark up to +60%): https://fex-emu.com/FEX-2312/
- FEX-2409 (carry flag and address modes, upwards of 10%): https://fex-emu.com/FEX-2409/
- FEX-2508 (up to about 39% FPS in Cyberpunk 2077, minimal in God of War): https://fex-emu.com/FEX-2508/
- FEX maintainer on the 10-30% range: https://github.com/FEX-Emu/FEX/discussions/5349
- FEX, "The scourge of x86 emulation" (TSO cost, 16 fps to over 140 fps): https://fex-emu.com/Scourge-of-emulation/
- box64 `docs/USAGE.md` (DynaCache, BIGBLOCK, CALLRET, STRONGMEM, FORWARD): https://github.com/ptitSeb/box64/blob/main/docs/USAGE.md
- box64 performances 2022 (7z 38-45%, dav1d 21-32%, glmark2 about 100%): https://box86.org/2023/05/performances2022/
- box64 v0.2.8 release notes (CALLRET 10% to 20% in some cases): https://boilingsteam.com/new-box86-and-box64-releases-for-may-2024/
- Tiaozhuan, indirect branch optimisation (10 host instructions to 1-2, +3.9% average, +19.4% peak): https://dl.acm.org/doi/10.1145/3703355
- Deflater, instruction inflation (QEMU more than 10x slowdown at 15x inflation; Rosetta 2 near 1.0): https://dl.acm.org/doi/full/10.1145/3640813 and https://xieby1.github.io/chinasys2024/
- Rosetta 2 against native on M1 Pro, Geekbench 5 (76.1% single, 78.1% multi): https://browser.geekbench.com/v5/cpu/compare/12051574?baseline=12052296
- Rosetta 2 78-79% of native: https://naofumi.blog/2020/11/23/the-performance-of-rosetta-2-and-windows-on-arm-tranlators-emulators/

## 6. Addendum, from the classic-literature review (not re-verified here)

Three figures arrived after the sections above, from a separate literature review; they are reported as that review's findings, not as my own reading of the sources.

- **Translation boundary cost: 39x when fragment linking is disabled** (Dynamo, HPL-1999-78). This sharpens the "order of magnitude" above into a number, and it is the strongest evidence that an unlinked region boundary is catastrophic rather than merely wasteful.
- **Reuse break-even 2,340 executions per page against a measured 452,420.** Translation is amortised about 193x over. Per-page translation cost is therefore not a term in the gap at all, which is the quantitative case for ranking persistent and AOT caching last.
- **Cross-ISA ceiling of about 65% of native** for a good engine (IA-32 EL on Itanium 2), that is 1.54x native time. This matters for how the queue is ordered: the target is not 1.0x, it is a band of roughly 1.5x to 2.6x, which is where Digitalis (1.35x to 1.7x on integer kernels) and box64 (2.2x to 2.6x on pure integer work) both sit. The gap from 13.29x to about 3x is the first milestone; the gap from 3x to 1.5x is the second, and it is the expensive one.

It also argues that 31 guest GPRs against about 14 usable host GPRs makes the register story a deficit rather than spare capacity, which is the correction in section 3, and that region shaping from measured edges rather than a plain invocation count is the one structural decision worth adopting early.

**Does any of this change the ranking?** Not the top. Register allocation stays first: region shaping cannot fix a per-instruction memory round trip, and the deficit is per instruction, not per region. Two adjustments:

- Chaining and region shaping merge into one item at second place, with edge-shaped regions as the cheap half of it. Edge shaping presupposes a guest-to-host map to link along, which is the same missing piece that blocks `BR`/`BLR` today, so it is one investment, not two.
- The heavy tier's gear-up rule (flat 1,000 invocations, 20-instruction floor) is the wrong shape, and the argument for measured edges is the reason. That does not promote the tier, because it still cannot fire on a five-instruction loop body. It does mean that if the tier is built, its entry rule should be edge-shaped from the start rather than inherited as a counter.
