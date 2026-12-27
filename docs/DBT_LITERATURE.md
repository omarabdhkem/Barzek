# Old dynamic binary translation literature vs. an arm64 to x86_64 engine

Prepared for Barzek. Everything below comes from papers I downloaded and read, except where marked `[inference]`.

## What I read

| Source | What it gave |
|---|---|
| Bala, Duesterwald, Banerjia, *Dynamo: A Transparent Dynamic Optimization System*, PLDI 2000 (`cseweb.ucsd.edu/classes/sp00/cse231/dynamopldi.pdf`) | The 9% / 22% result, the split between trace formation and optimization |
| Same authors, *Transparent Dynamic Optimization: The Design and Implementation of Dynamo*, HP Labs HPL-1999-78, 102 pages (`homes.cs.washington.edu/~bodik/ucb/cs703-2002/papers/dynamo-full.pdf`) | The engineering detail: register allocation decision, fragment linking, working-set flushing, PA-8000 analysis |
| Dehnert et al., *The Transmeta Code Morphing Software*, CGO 2003 (`safari.ethz.ch/digitaltechnik/spring2019/.../dehnert_transmeta_code_morphing_software.pdf`) | The cost of speculation: commit/rollback, alias hardware, self-modifying code |
| Klaiber, *The Technology Behind Crusoe Processors*, Transmeta white paper, Jan 2000 (`web.stanford.edu/class/cs343/resources/crusoe.pdf`) | Machine model, why the host was a VLIW with 64 registers |
| Ebcioglu, Altman, *DAISY*, IBM RC 20538 (tech report version of ISCA 1997) plus the authors' later 2-page retrospective | The reuse-factor break-even analysis, compiler overhead numbers |
| Baraz et al., *IA-32 Execution Layer*, MICRO-36, 2003 (`cecs.uci.edu/~papers/micro03/pdf/goldenberg-IA32ExecutionLayer.pdf`) | The closest analogue to our problem, and the only measured cross-ISA numbers with the right shape |
| Bellard, *QEMU, a Fast and Portable Dynamic Translator*, USENIX 2005 (`usenix.org/legacy/.../bellard.pdf`) | The baseline every modern engine inherits |
| Hwu et al., *The Superblock*, Journal of Supercomputing 7, 1993 (`web.eecs.umich.edu/~mahlke/courses/583w24/reading/hwu_jsuper93.pdf`) | What superblock formation was actually for, and what it cost |

Could not get: IBM RC 21665 (BOA). Every mirror I tried (domino.watson.ibm.com, CiteSeerX) timed out or returned HTML. I am not going to describe BOA from memory. From the DAISY retrospective and from IA-32 EL's related-work section, BOA is a hardware/software co-design proposal (a VLIW with translation support), and the transferable software content is likely near zero, but that is a guess and I did not verify it. Also unread: Hiser et al., *Improving Region Selection in Dynamic Optimization Systems* (MICRO 2005), no free copy.

## 1. What fell out of use, and why

The honest pattern: almost nothing in this literature was abandoned because it was wrong. It was abandoned because the machine underneath it changed, or because a simpler scheme became good enough at the scale where the technique was needed.

**Trace selection and fragment layout (Dynamo).** Still used in DynamoRIO and Pin, gone from QEMU-derived engines, which translate one basic block (or one statically shaped region) at a time. The reason it stopped paying is specific: Dynamo measured on a PA-8000, a 4-issue machine with a 56-entry reorder queue, a 256-entry branch history table, a **32-entry branch target cache**, a 5-cycle mispredict penalty, and, in the paper's own words, "most indirect branches are not predicted at all". Dynamo's transform turned taken branches into fall-through branches and turned indirect branches into predictable conditional ones. A modern desktop core has a 500+ entry reorder buffer, a TAGE-class conditional predictor, a history-based indirect predictor, and a micro-op cache that already removes decode from the hot path. The mechanism Dynamo exploited has largely been absorbed into hardware. `[inference, but well supported: the paper's own microarchitecture section is the evidence for what the hardware did not have]`

**Fragment linking and exit stubs (Dynamo).** Not abandoned. QEMU's direct block chaining is the same idea. Worth knowing the number anyway: with linking disabled, Dynamo's average slowdown is **39x** (Figure 27, HPL-1999-78). That is the price of returning to a dispatcher on every region exit with a full software context save. Any engine that does a table lookup per exit is paying a tiny fraction of that, not the whole thing.

**Working-set based code cache flushing (Dynamo).** Fell out because 64-bit address spaces made code caches effectively unbounded, and QEMU never evicts. The reason it fell out does not hold for every consumer of a general engine: a host that gives the engine a fixed window still needs eviction, and the Android bridge is the concrete case, since its window is 1 to 2 GiB shared with ART. Digitalis shipped with a real bug where the translator took 364 MB of that window and exhausted it. This is the one piece of Dynamo's memory management a bounded-window consumer still needs, and the engine is general, so the mechanism belongs to the engine rather than to the bridge.

**Two-phase translation with instrumented cold code (IA-32 EL).** Cold blocks carried use counters *and* instrumentation recording per-instruction facts (which accesses were misaligned, which SSE formats were used, the x87 top-of-stack). Only 5 to 10% of cold blocks reached the heating threshold, and hot trace selection then accounted for 95% of execution time. It fell out of use because one-pass translation is far simpler and because most of what IA-32 EL instrumented for was x86-on-Itanium specific: misalignment avoidance, x87 stack rotation, MMX/FP aliasing. An arm64 guest needs none of those. The *edge counters* are the part that is still worth having, and they are the part modern engines dropped.

**Fixed register mapping, enabled by block-head speculation (IA-32 EL).** IA-32 EL kept the guest FP stack in a *fixed* mapping to Itanium registers, and paid for the assumption with one check at each block head, bailing to a fixup on mismatch. Measured success rate: **99 to 100%** for the FP stack, close to 100% for FP/MMX aliasing, under 0.2% of operations needing conversion for SSE formats. This fell out because QEMU's per-block allocator is simpler and portable, and because at QEMU's baseline (4 to 10x slower than native) boundary spills are lost in the noise.

**Commit/rollback and alias hardware (Crusoe).** Fell out because the hardware disappeared. The paper is unusually honest about what the software-only version costs: suppressing memory reordering entirely costs a mean **33.1%** on applications (97% on tomcatv), and running without the alias hardware still costs **23.5%**. You cannot get that back in software. Not our problem, and section 2 explains why.

**Self-checking translations and fine-grain protection (Crusoe).** Fell out because the price was measured and it was high: self-checking adds a mean **83% to code size** (58 to 100%) and a mean **51% to molecules executed** (11 to 124%). Page-level write protection for self-modifying code costs 7.7x to 59.4x more faults and 1.02x to 3.8x slowdown (Win98 boot 3.8x, Quake 1.02x). Engines chose notification instead, which is what Berberis does with IC IVAU.

**VLIW and superblock scheduling (DAISY, BOA, Crusoe, Hwu).** Fell out because out-of-order cores extract that ILP themselves. The superblock paper's own numbers are the warning: 53% to 293% improvement, but on a 4-issue *in-order* machine, for +23% to +355% code size and up to +522% compile time.

## 2. Would any of it pay for Barzek

### First, the register premise is wrong in one direction and right in another

The brief says the host has registers to spare. For GPRs it does not. arm64 gives the guest 31 general registers plus SP and PC. x86_64 gives the host 16, of which SP and usually BP are spoken for, leaving about 14. Every system in this literature had the opposite problem: DAISY had 64 host integer registers against PowerPC's 32, Crusoe had 64 against x86's 8, IA-32 EL had 128 against x86's 8. **So this literature contains no answer to a GPR deficit, because none of it ever had one.** That is a real negative finding, not a gap in my reading.

The premise is right for vectors. With AVX-512 the host has 32 zmm registers against the guest's 32 V registers, so a fixed 1:1 vector mapping is possible, which it is not on AVX2 (16). And the mask registers k0 to k7 have no guest counterpart at all. If NEON-to-SSE spill traffic is one of the four costs the engine currently pays, AVX-512 plus a fixed vector mapping is where that cost goes away.

Intel APX doubles GPRs from 16 to 32 (`intel.com/.../advanced-performance-extensions-apx.html`). As of October 2026 no shipping part has it; Windows Insider enablement was being added for Nova Lake, Xeon first (`tomshardware.com`, 27 Oct 2026). So the GPR deficit is a 2027+ problem, and a fixed GPR mapping today can pin at most about 11 of the guest's 31.

### The four things worth doing, in order

**1. Shape the region from measured edges, not statically at first encounter.**

This is the highest-value and cheapest item. Dynamo's measured gain came overwhelmingly from *forming* the trace, not from optimizing it: "Fragment optimization accounts for approximately 3% of the total gains on average" out of a 9% total. IA-32 EL did the same thing with counters, and its trace selection accounted for 95% of execution time with only 6% of hot blocks suffering a premature exit. Barzek does the opposite: a region is whatever the code map gives the translator, translated on first encounter, and there is no second stage to hand it to. A per-address cache records that an address has been translated; nothing counts how often it ran, and nothing reconsiders the shape once it is chosen. So the engine does not have the information Dynamo and IA-32 EL used, and no place to put it. There is no gear-up in the code today, and no tiering.

Concretely, for a translator that has none of this yet: a saturating counter per region exit (the exit path already exists), a hotness threshold at which a region is translated again, and re-formation along the observed hot path instead of re-optimizing the statically guessed one. All three would be new. That is what makes this the cheapest item on the list rather than a rewrite: the counters are cheap, and nothing in the current design has to be removed to add them.

One caution from the same paper. The part of Dynamo's gain that modern hardware absorbs is the *layout* part (fall-through, fewer taken branches). The part it does not absorb is the *inlining* part: Dynamo grew traces across calls and returns, and eliminated the return branch when the matching call was already in the trace. Barzek calls the callee as a separate body rather than growing the region through it, so it never does this. If there is one thing in Dynamo to copy literally, it is that. `[inference: the paper does not split its 6 points between layout and inlining]`

**2. Fix the register mapping across the whole image, and pay for it with a check at the region head.**

Dynamo considered recomputing register allocation per fragment and rejected it, in these words: "any re-allocation must restore the original register mapping at fragment exit points. Shifting the registers to obtain the original mapping when exiting the fragment would be too costly compared to the expected benefits". Barzek does not face that tradeoff yet, because it has no register allocation at all: every guest register lives at a fixed offset in the frame and is loaded and stored around the instructions that use it, so there is no mapping to shift at a boundary and no allocation to recompute. `docs/SPEED_GAP.md` says the same thing at the top of the document. Dynamo's argument becomes live here only once a mapping exists to argue about.

Dynamo could keep the guest's own allocation because host and guest register files were identical. We cannot. The cross-ISA version of the same idea is a *fixed partial* mapping: pin the guest registers that the guest compiler keeps live across calls (x19 to x28) plus SP, home everything else at fixed offsets in the context block, and never renumber at a boundary. IA-32 EL is the evidence that this works when the mapping cannot be complete: fixed FP mapping, one predicate checked at the block head, 99 to 100% success.

Two consequences worth noting. It costs one store per definition of a memory-homed guest register, though x86 addressing modes fold the reload into the consumer, so the cost is the store, not the load. `[inference]` And it makes translations independent of allocation context, which is what a content-addressed persistent cache needs, since the same guest region then always produces the same host code.

Cheap test before building it: count spill and reload instructions in the translator's output as a fraction of all emitted instructions. If it is under about 5%, this technique has nothing to win and should be dropped.

**3. Make code cache exhaustion a flush, not a failure.**

Dynamo flushed its fragment cache 46 times during a single m88ksim run and came out *ahead*: +0.51% average over not flushing, +1.74% on the five programs that did not bail out, because re-forming traces re-biases the branch predictions. So flushing on a working-set signal is not a memory-management compromise that costs speed; on that machine it bought speed. Given Digitalis's JIT-window bug, this is the cheapest robustness win available, and it is also the mechanism that lets a region's shape adapt when a program's hot path changes, which Barzek currently has no way to do at all.

**4. Record state reconstruction maps before any optimizing tier exists.**

Dynamo split its optimizations into "conservative" (precise signal context can still be built) and "aggressive" (it cannot), and only ran aggressive where it could log compensation actions. IA-32 EL recorded reconstruction maps per hot block. Barzek has no optimizing tier to justify this today: one translator, and it neither reorders nor deletes a guest instruction, so nothing currently moves or deletes one that can fault. The argument is about the tier that would. The moment loop hoisting or dead code elimination is added, the maps stop being optional, and this is not a speed optimization when it happens; it is the difference between a correct guest PC in a SIGSEGV handler and a wrong one. Recording them before that tier exists is cheap at translation time and expensive to retrofit.

**5 (measure first). Link region exits directly.** Only if region exits per 1000 guest instructions turns out to be high. Dynamo's 39x is the ceiling on what this can matter; a modern indirect predictor will make the real number small.

### What not to build

- **VLIW and superblock scheduling.** The host is out-of-order. The superblock paper's 53% to 293% was for in-order issue.
- **Alias speculation with hardware rollback.** The hardware does not exist, and we do not need the speculation: the guest is arm64 (weak memory model) and the host is x86 (strong), so the host's ordering is already stronger than the guest requires. That is why neither Digitalis nor teto has a memory-model subsystem. Crusoe needed the machinery because it was running x86, the strong-model guest, on a VLIW.
- **Misalignment avoidance.** x86 does not penalize it and arm64 does not require avoiding it. IA-32 EL spent real engineering here, and it was worth a lot on Itanium: one workload went from 1236 seconds to 133 seconds once misalignment detection and avoidance were added, a 9.3x win. None of that transfers to an arm64 guest on x86.
- **Bailing out to native execution.** Dynamo could fall back to running the same binary natively. Cross-ISA, there is nothing to fall back to.

## 3. What the old work actually measured

| System | Number | Hardware | Does it transfer? |
|---|---|---|---|
| Dynamo (PLDI 2000) | +9% average, +22% max (li, m88ksim), +18% perl, +14% compress, over +O2 binaries; overhead under 1.5% | HP PA-8000, 4-issue, 56-entry reorder queue, 32-entry BTAC, 5-cycle mispredict, most indirect branches unpredicted; HP-UX 10.20; SPECint95 minus gcc; 150 KB fragment cache | Partly. Same ISA, so no impedance to pay back. The number is an upper bound on what trace formation is worth when nothing else is wrong |
| Dynamo (HPL-1999-78) | 7.37% average; 1.4% overhead; 39x slowdown without linking; +1.74% from working-set flushing | same | The 39x is the important one, and it is about boundary cost, which is architecture independent |
| DAISY (RC 20538, Table 5.9) | Break-even reuse factor 2340 (realistic) or 60 (optimistic), assuming 3900 translator instructions per guest instruction; measured reuse on SPEC95 mean **452,420** per page | VLIW model, 1 GHz assumed, ILP 4 vs 1.5 | Transfers as a bound: above a couple of thousand reuses per translated page, translation cost is irrelevant. Supports aggressive tiering thresholds |
| IA-32 EL (MICRO-36) | **65% of native** on SPECint2000 (39% crafty to 104% mcf), 1 GHz Itanium 2, 3 MB L3; 95% of time in hot code; 5 to 10% of cold blocks heat; 6% premature exits; FP-stack speculation 99 to 100% | Itanium 2, in-order VLIW, a hostile host for x86 code | Yes, this is the right reference point. Cross-ISA, different register file, different flag model, two-phase translator, and it landed at 65% |
| QEMU 0.4.2 (USENIX 2005) | 4x slower than native on integer, 10x on FP, x86-on-x86 user mode; software MMU adds another 2x | 2005-era x86 host | This is the baseline we are trying to leave |
| Crusoe (CGO 2003) | No throughput number at all. Costs: 33.1% mean app degradation without reordering, 23.5% without alias hardware, 1.02x to 3.8x from page-protected SMC, +83% code size and +51% molecules from self-checking | TM5800 simulator plus boots of DOS, Win95/98/ME/NT/XP, Linux, OS/2 | The costs transfer as a warning; the performance story does not exist in the peer-reviewed paper |
| Superblock (1993) | +53% to +293% over base compilation, +23% to +355% code size, +101% mean compile time | 4-issue in-order model | No |

One more thing this table says, which is not in any single paper: **the Crusoe paper never publishes a throughput number.** The performance claims that circulated for Crusoe came from vendor MIPS/Watt figures and from third-party reviews, not from a measurement anyone could check. That is worth remembering when someone cites Crusoe as evidence that a translation layer can be fast.

## 4. The calibration problem

Every technique in section 2 is worth single-digit percent, and the papers say so: 9% for Dynamo's whole toolkit, 1.74% for cache flushing, 65% of native for Intel's best cross-ISA effort. Meanwhile the published band for a good cross-ISA engine today is 65% to 90% of native: IA-32 EL at 65% (measured, above), and, from the earlier survey in this thread rather than from anything I read this time, Rosetta 2 at 78 to 79% on Geekbench, box64 at about 85% on one game, and FEX at 10 to 30% slower.

Barzek's only published number is 13.29x native time, about 7.5% of native. The gap to that band is more than 10x. No combination of trace selection, fixed register mapping and cache flushing closes 10x; they are worth perhaps 10% on top of a working pipeline. `[inference: extrapolating single-digit percentages from a different architecture pair]`

So the answer to the question as asked is: **this literature has a few percent for us, and one structural decision (region shaping from measured edges) that is worth adopting early because it changes the interface between the tier that translates and the tier that optimizes. It does not have the 10x.** The 10x is in the baseline: how many host instructions one guest instruction becomes, and how much of the guest's work the host can do natively. IA-32 EL got to 65% of native on a *worse* host with a two-phase translator, so 65% is reachable; nothing in 1997 to 2005 tells you how to get from 7.5% to there.

## 5. Old science and physics books

None of the physics ones are relevant, and I would rather say so than stretch. The only physics-adjacent idea that ever shaped processor design is energy per operation, and that is a power constraint. The stated goal here is speed on a desktop, where power is not the binding constraint, so it does not enter the design.

Two old *computer* books do bear on this, briefly:

- **Wilkes, Wheeler and Gill, *The Preparation of Programs for an Electronic Digital Computer* (1951).** The first subroutine library, the first relocating loader, and the "Wheeler jump", which is the return address stored in the caller's own instruction. That is the ancestor of the link register, and modelling the guest's call and return convention at 1:1 scale is a thing a translator has to get exactly right. Relevant for an afternoon, not a season.
- **Buchholz (ed.), *Planning a Computer System: Project Stretch* (1962)**, the chapter on the look-ahead unit. Precise interrupts were invented there. Precise state reconstruction is *the* structural problem of dynamic translation: it is why Dynamo has compensation code and why IA-32 EL records reconstruction maps. Read that chapter, not the book.

If he wants the single paper rather than a book, it is Sites et al., "Binary Translation", CACM 1993, which names precise exceptions and self-modifying code as the two hard problems and is the taxonomy everything after it uses. I did not read it for this report, so treat that as a pointer, not a citation.
