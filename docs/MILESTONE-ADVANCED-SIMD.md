# Advanced SIMD: the four string bodies glibc's vector code hides in

**What this cannot do, stated first.** It does not move the corpus's coverage ratio. Four bodies out of 9,325 functions is four ten-thousandths of the pinned corpus, and every one of them is a string routine whose vector path is the fast path around a scalar loop that already lowers. After this milestone the project can say it decodes and lowers the four bodies that stand between `netname2host` and a working `strncpy`; it cannot say anything about SIMD in the corpus at large, where the vector code lives in `libstdc++` and `libssl`, and it cannot say anything about speed. A lane-by-lane lowering is correct or it is not, and this milestone is only about which.

**The four addresses are the acceptance set**, named in `docs/MILESTONE-CORPUS-RUNS.md` when the specimen there was changed by measurement. Each refuses today on words in the Advanced SIMD encoding space, inside its first 0x30 bytes:

| body | address | range (FDE) | bytes | refuses at | the word |
| --- | --- | --- | --- | --- | --- |
| `strchr` | `0x9d8c0` | `0x9d8c0..0x9d96c` | 172 | `+0xc` | `0x4c407041` - a structure load of 16 bytes, `ld1 {v1.16b}, [x2]` |
| `strnlen` | `0x9fd00` | `0x9fd00..0x9fdb8` | 184 | `+0xc` | `0x4c407040` - the same shape, `ld1 {v0.16b}, [x2]` |
| `strncpy`'s callee | `0xa3300` | `0xa3300..0xa343c` | 316 | `+0x28` | `0x3cdf0081` - a 128-bit load (`q` width) with a writeback addressing form |
| `strncpy`'s callee | `0xa3d00` | `0xa3d00..0xa3e20` | 288 | `+0x2c` | `0x3ca36800` - a 128-bit store (`q` width) with a writeback addressing form |

Ranges read with `readelf --debug-dump=frames` against the object `scripts/corpus.lock` pins (`.deb` sha256 `0966fc3d…4f5`), at `5c8a444`. The two unnamed bodies are FDE starts and have no symbol, which is why the map reaches them at all: that was the previous milestone's work, and this one starts from it.

**The first 0x30 bytes of each body show what the four need**, and they need more than the one refusing word:

- **the 128-bit load and store family** - the four words above: a structure load with a byte-wise arrangement, and a `Q`-width load and store. **The writeback forms are not one form and the order is not cosmetic:** `strchr+0x68` is `0x3cc20c41`, `ldr q1, [x2, #0x20]!`, a *pre*-index - the writeback happens before the access - while a structure load's increment is post. A lowering that assumes one order reads the wrong sixteen bytes and, worse, leaves the pointer where the other form would have put it;
- **copy and immediate** - `dup v0.16b, w1` (`0x4e010c20`) and `movi` (`0x4f01e664`), which is how a byte pattern is broadcast across a vector. **`DUP` has two forms and only one of them decoded, and the gap was the one that mattered:** the element form `DUP Vd.16B, Vn.B[index]` decoded, the general form `DUP Vd.16B, Wn` - the one at `strchr+0x8`, `0x4e010c20` - did not, and that is what stopped `strchr` first. `6ad9853` decodes both. The paragraph stays because the shape of the gap is the lesson, not the gap: a decoder that supports one form of an instruction reads as supporting the instruction, and the next reader will make the same mistake about the next family;
- **a narrowing shift** - `0x0f0c8445` is `shrn v5.8b, v2.8h, #4` at `strchr+0x24` and `+0x88`, not a second `movi` form. It reads eight halfwords and writes eight bytes, which means the source and destination lane widths differ and a lowering has to say which of the two a value is in;
- **the three-same logical and arithmetic family** - the `orr`/`bic` and `add`/`sub` opcodes, plus one shifted form (`0x4e209822`, `0x6e208c23`, `0x6ea41c62`);
- **one scalar floating-point move**, `fmov x1, d5` (`0x9e6600a1`), which carries a vector's low lane back into an integer register - not Advanced SIMD, but in the same bodies and on the same path;
- **a pairwise operation, and it is the word that decides this milestone**: `0x6e22a445` is `umaxp v5.16b, v2.16b, v2.16b` at `strchr+0x5c` and `+0x74`. It is the reduction that finds the maximum across the sixteen bytes the load brought in, it is not optional for `strchr`, and this page's first draft put pairwise operations out of scope. That was wrong and is corrected below.

## What is already true, and why that decides the order

The decoder refused these words when this page was written, and the map already held these bodies. Some of the words have since decoded - `DUP`'s general form at `6ad9853` - so what follows is the shape of the work, not a list of what is still red at every head; the head each claim is read at is named where the claim is made. That is the whole starting position, and it is different from the one the previous milestone started from: nothing here is discovery. `.eh_frame` gave `0xa3300` and `0xa3d00` their places in the map, the ifunc slots are resolved, and `jrand48_r` has run and matched qemu.

**The vector register file already exists, and this page's first draft said it did not.** `GuestMemory` carries `vector_registers: [[u8; 16]; 32]` (`crates/translation-core/src/memory.rs`), so the file lives in the guest memory the block is handed, one per sandbox. A value written into `v0` survives a call boundary on both backends and two sandboxes do not share one; the test that proves it is green at `9c37be1`. The correction is here rather than quietly removed because a plan whose first step turned out to be already true is a plan that measured early, and that is cheaper than the alternative. What this milestone has to do with that file is pin it, not build it.

So the order is decided by that gap rather than by the addresses. **The smallest body is `strchr` at 172 bytes**, and it is also the only one of the four that a test can name: it is an exported symbol, so the differential can call it by name and compare against qemu without going through `strncpy` first. It goes first, and the two unnamed bodies go last.

## The gate: six steps, and the test that decides each

| # | what has to be true | decided by |
| --- | --- | --- |
| 1 | the vector file that exists stays a boundary: a value in `v0` survives a call boundary, both backends agree about it, and two sandboxes do not share one - already true, pinned so that it stays true | the test that proves it at `9c37be1` stays green at the head being claimed, and a second test writes a pattern into `v0`, stores it byte-wise, reads it back after a call on both backends and compares |
| 2 | `strchr` translates and runs, and its answer is qemu's - **met at `5bfb0f5`, re-met at `m6-simd-shapes` with the loop path fixed** | the blocker report over the name prints `1 of 1 lower end to end`, and a differential over a table of haystack/needle pairs returns qemu's value and qemu's pointer offset; `crates/translation-core/tests/strchr_arm64.rs` holds both backends to qemu's six answers, chosen by the body's branches: a match in the first vector, a match in a later vector, the last byte, absent, and the empty string. The first three of those were the whole table until the loop was found broken - see below |
| 3 | `strnlen` translates and runs, and its answer is qemu's - **met at `de35487`, and it needed no new instruction** | the same shape, with the truncation case included: a length past `maxlen` (32, answering 11), one exactly at it (11, answering 11), and one under it (4, answering 4), each compared with qemu; `crates/translation-core/tests/strnlen_arm64.rs` holds both backends to those three answers |
| 4 | `0xa3300` and `0xa3d00` translate and run, and their answers are qemu's - **met, in two commits** | both bodies entered at their FDE start with arguments the caller builds, each compared with qemu on the return value **and on every byte of the destination buffer, not only the bytes the routine wrote**: `crates/translation-core/tests/memcpy_arm64.rs` for `0xa3300`, introduced at `a17b7f7` - a 64-byte destination pre-filled with `0x11`, 37 bytes copied, and the other 27 compared as untouched; `crates/translation-core/tests/memset_arm64.rs` for `0xa3d00`, introduced at `a08b664` - the same 64/37/27 shape with `0x5a`. The expected values in both come from qemu running the same bytes through `scripts/memcpy-oracle-caller.py` and `scripts/memset-oracle-caller.py`, not from the engine |

**Step 4 is not eight instructions, and it is not all Advanced SIMD.** The two bodies carry eight words that refuse, and four of them are **scalar floating-point load and store at `S` width** - `0xbd000000` and `0xbc237800` at `0xa3d00+0x54` and `+0x58`, and two `STUR` forms at `+0x5c` and `+0x60` - not vector forms at all. A step labelled Advanced SIMD that quietly swallowed them would claim SIMD coverage it does not have and hide scalar coverage it does. What those eight words actually need is **two addressing shapes**: the unscaled immediate form (`LDUR`/`STUR`, no writeback) and the register offset form, each parameterised by width. Two implementations close eight words. "Eight refusing words" reads as eight pieces of work, and it is not.
| 5 | the specimen that was withdrawn comes back: `netname2host` calls `strncpy`, and the pair matches qemu - **met at `m6-simd-shapes`** | a differential that calls `netname2host` with all six bodies mapped at their own addresses, compared with qemu on the return value and the buffer's bytes; `crates/translation-core/tests/netname2host_arm64.rs` holds both backends to qemu's answer for the name `"1.2.3.4.example.com@x"` and a length of 32 |
| 6 | the four are measured where they are claimed - **met at `fbc1ad1`** | the census prints the four as lowering at the head being claimed, with the commit in the same line, and the two unnamed ones are counted by address rather than by name because they have none: `0x9d8c0` refuses 0 of 43 words, `0x9fd00` 0 of 46, `0xa3300` 0 of 79, `0xa3d00` 0 of 72, and `0x133e00` 0 of 35 with the other five bodies present. The corpus-wide count below is the same measurement taken where it cannot be flattered by the fixture |

**Why step 1 is a pin and still first.** It is not a gap: the file exists and the boundary works. It is first because every step after it writes through that file, and because a boundary that silently stops working is the exact defect this project has already had once - the repair's second step found the entry stub zeroing `sp`, one backend running while the other faulted. A pin costs one row and keeps the milestone honest about where its work starts, which is the decoder at step 2.

**The `strnlen` result that matters more than the row.** It ran on the capability `strchr` built, with no new instruction decoded and no new lowering - one glibc function served by what the first one needed. That is the difference between a capability and a fixture shaped to fit one function: a fixture passes once, a capability passes again on the next body. It is also the only evidence of that kind this milestone will have before the two unnamed bodies, which is why the row says so rather than recording a second green tick.

**Why the two unnamed bodies come last.** They are the largest (316 and 288 bytes), they have no symbol, and their first 0x30 bytes already mix the load/store family with integer work and a `movi`. They are the milestone's confirmation, not its start: if `strchr` and `strnlen` run and these two do not, the page has found a real limit and can say which words it is.

**What step 5 found before it could pass.** The specimen could not run, and the reason was not in the specimen. `strchr` compares a whole vector at a time, and the decoder read `LD1 {Vt.16B}, [Xn]` as its post-index form, advancing the base sixteen bytes the encoding never asked it to advance. The fast path does not use the base again, so every match in the first aligned sixteen bytes came back right; the loop uses the base as its aligned start, so every match past the first vector came back null. `netname2host` searches for the `@` at index 19 of its name, took the loop, and returned 0 without ever reaching `strncpy`. Both backends agreed on the wrong answer, because both were built from the same decoder - and the differential passed for as long as the bug existed, because its three cases all returned before the loop. That is the failure a differential is most exposed to and it now has a section of its own in `docs/TESTING.md`.

**Why the withdrawn specimen returns only at step 5.** `netname2host` is 140 bytes of ordinary code; what stopped it was its callees. Putting it back at the end is the test that the four bodies are not four passing fixtures but a working string implementation: `netname2host` calls `strchr` twice and `strncpy` once, and `strncpy` calls `strnlen` and reaches both unnamed bodies.

## What the lowering is, and the claim it does not make

The host is x86-64. A 128-bit guest register can be lowered lane by lane into integer code, or mapped onto the host's own vector registers. **This milestone takes the first and says so**, because it is the one that can be checked word by word against the architecture and does not depend on the host's instruction set matching the guest's arrangement rules. The consequence is stated rather than hidden: a lane-by-lane `strchr` will be slower than the scalar loop it replaces, and **no speed claim is made or implied by this milestone**. Speed is the register allocator's and the harness's business, in that order, and neither is here.

**What is forbidden is approximation, not lane crossing.** This page first wrote the rule as "no lane-crossing operation", which would have refused `umaxp` because of the category it belongs to rather than because of what it does - and `umaxp` is the instruction `strchr` cannot work without. The rule that replaces it: an operation is in scope when it can be expressed **exactly** as named input lanes, a permutation and a compare, with every intermediate value a value the architecture names. `umaxp v5.16b, v2.16b, v2.16b` qualifies: pairwise max of two vectors is a permutation of the lanes followed by a lane-wise maximum, and both steps are themselves instructions this milestone lowers. A table lookup with a variable index across a whole vector does not qualify the same way and is named and refused until it has its own definition.

**So this milestone is one operation bigger than the page first said**, and the page says so rather than letting the step count imply otherwise. The six steps stand; what grew is the work inside step 2, because `strchr` needs `umaxp` and `shrn` in addition to the four words in the table.

**The guard that replaces the old prohibition, and it is the one that matters:** an exact lowering is asserted against the architecture's definition of the operation, never against the other backend. Two backends built from the same wrong idea agree with each other - this project has paid for that once already, with the `lsl`/`ubfm` mask that both backends dropped high bits with and only an architecture assertion caught.

**The guard made the page's own argument before the page did.** The first `strchr` differential returned `0x2000000b` for all three needles - found at the first byte, found at the last, absent - while qemu answered `0`, `10` and absent. Every compare was against zero, and both backends agreed on it. What caught it was the expected values being qemu's; a differential that only required the two backends to agree would have called it green. That is this page's argument, made by the code at `6ad9853` before it was written here.

## What is deliberately not in it

- **SIMD beyond these four bodies.** No corpus-wide vector coverage, no `libstdc++`'s or `libssl`'s vector code, and no new number for the decoder's share of the corpus. The four are the acceptance set and nothing else is measured by this page.
- **The IR.** Still deferred, still not gestured at. Nothing here depends on it.
- **The run-share harness.** What share of the corpus runs is a different measurement; four bodies is not a share.
- **Speed, and the register allocator.** Stated above: the lowering is chosen for correctness, and the cost of that choice is not measured here.
- **Any release.** No tag, no beta, no date, no gate written as if a tag existed. When the release happens is the owner's decision and this page does not make it.
- **The Android bridge.** Nothing here touches `proxy-bridge`.

## What would stop this rather than let it land unmeasured

- **The vector register file is a layout change, and the stubs write the context at fixed offsets.** A new field in `GuestContext` is not only a new field: the bridge's stubs address the context by number, `GUEST_CONTEXT_SIZE` and the prologue's frame arithmetic are derived from it, and every one of those is a place where a size that moved is silently a different field. That is not hypothetical - a change that reordered two fields moved `fault_address_valid` and `pc` under the stubs, and what caught it was `the_stubs_field_offsets_are_the_contexts_field_offsets` (`crates/proxy-bridge/src/abi_bridge.rs`) comparing each stub offset against `offset_of!` for the field it claims to write. `frame_slots_match_the_guest_context_layout` (`crates/translation-core/src/translator.rs`) is the same guard on the translator's side. **Both stay green through this milestone, and a step that adds the vector file is not done until they do** - a step that adds fields and skips them is a green that means nothing.
- **If a lane-by-lane lowering cannot express an instruction the four bodies actually use**, the milestone stops at that instruction, names it with its address and the body it is in, and comes back as a question. The failure to avoid is a lowering that produces a plausible wrong lane and a differential that agrees with it because both backends were built from the same wrong idea - this project has already paid for that once, with the `lsl`/`ubfm` mask that both backends agreed on and the architecture assertion caught.
- **If qemu cannot run a body the engine runs**, the comparison is not skipped silently: the test says which side it could not run, and the census line says the same.
- **If the four bodies turn out to need an instruction from outside Advanced SIMD** - `SVE`, `SME`, or a system register the engine does not carry - that is named as out of scope in the same breath, not lowered partially.

## How this relates to the pages around it

- `docs/MILESTONE-CORPUS-RUNS.md` names this milestone and its acceptance set; that page owns the specimen and the funnel that chose it. This page owns the four bodies and the decoder work.
- `docs/COVERAGE.md` owns the corpus numbers, and the scoreboard owns their current values. This page quotes neither: it names the four addresses and the head they were read at.
- #217 (the CI job that certifies rows at the tagged head) is not built by this milestone. The census line in step 6 is the same requirement, and the issue still owns the job's design.

## Constraints

- Every number carries the commit it was measured at and the command that produced it, in the same sentence.
- Nothing here may depend on a codespace being started.
- A row is signed only at a head whose tests are green, and the verdict comes before the merge.
- The corpus list is closed before any measurement; nothing here adds a library to it.
- A test that skips is not a green, and a differential that agrees with itself is not a comparison: the four bodies are compared with `qemu-aarch64`, not with the interpreter alone.

## The census at the head being claimed

`crates/proxy-bridge/examples/lower_gap_census.rs` answers one question over a
manifest from `scripts/blocker-report.py`: is there any word the decoder accepts
and the lowering refuses? Each distinct word is offered to the translator as a
two-word body, the same shape the registry guard uses, and only a `NotLowered`
refusal counts - a branch whose target leaves a two-word body is not a lowering
gap, and counting it as one would have reported 11,897 of them.

At `fbc1ad1`, over the five pinned libraries:

| library | words | distinct | decode | lower | decode but do not lower |
| --- | --- | --- | --- | --- | --- |
| libc.so.6 | 141,048 | 32,265 | 32,170 | 20,273 | 0 |
| libsqlite3.so.0 | 109,625 | - | - | - | 0 |
| libstdc++.so.6 | 227,035 | - | - | - | 0 |
| libssl.so.3 | 26,886 | - | - | - | 0 |
| libz.so.1.3.1 | 10,335 | - | - | - | 4 |
| all five | 514,929 | 100,788 | 100,553 | 53,438 | 0 |

The four were one form, `CMHS Vd.4S, Vn.4S, Vm.4S` (`0x6eb63c21`, `0x6eb63e94`,
`0x6ebc3c00`, `0x6ebc3f5a`), each appearing once in zlib. They were exactly the
case the two-layer refusal exists for, and the refusal said the right thing:
`decodes, but this translator has no lowering for it`. The 32-bit form is now
lowered - lane by lane, because SSE2 has no unsigned 32-bit minimum - and the
same census at the head that carries it reads **0 of 514,929 words**: across the
five pinned libraries there is no word the decoder accepts and the lowering
refuses. The scoped claim this replaces was 8 KiB around the four string bodies.

## Open items

- **The interpreter does not execute two instructions the translator runs.**
  `MSR TPIDR_EL0, Xt` and `DC ZVA, Xt` both have a lowering, so the translated
  path runs them and the reference model does not. The refusal used to report
  `word: 0`, which read as a decoder refusal for a word the decoder accepts;
  there is now a third variant, `NotExecuted`, that names the word and says the
  interpreter is what stopped, and `tests/interpreter_refusal_names_itself.rs`
  pins the asymmetry on both backends. Closing it means giving the interpreter a
  guest thread pointer and a cache-line zero, which is a change to the reference
  model rather than a refusal fix.
- **The 64-bit `ldp`/`stp d` pairs are refused by `is_supported`.** The vector
  pair's offset bug was fixed at the 128-bit width the translator carries; the
  64-bit form would have the same gap if it were widened without its own test.
- **The `memset` and `memcpy` oracle callers have no CI job.** Both scripts are
  committed and both ran locally against qemu; neither runs on a runner yet.
- **The step-5 oracle runs on a runner, but has not yet been seen green there.**
  `netname2host-oracle` builds the caller, runs it under qemu, runs the same unit
  through both backends and compares the return value and all 64 bytes of the
  buffer with `scripts/netname2host-oracle-check.py`. It was run locally, where
  the check passes and fails on a deliberately wrong input; the first run on a
  runner is the next observation owed.
- **The structure load's family has two encodings, not four.** The manual gives
  `LD1` (multiple structures) as "No offset" and "Post-index" only; there is no
  immediate-offset form. The post-index encoding splits on `Rm`: 31 is the
  immediate form (`[Xn], #16`) and any other register is `[Xn], Xm`. All three
  are now decoded and lowered, each with a both-backends test. Across the five
  pinned libraries the post-index encoding appears four times and every one is
  the immediate form, word `0x4cdf7041`; nothing in the corpus uses the register
  form, so that one is a completeness item and not a coverage one. The other
  arrangements - 8-byte, four-register and the rest - are still refused.

## The refusal count, and where it comes from

The figures quoted while this class was being worked - 741 three-same words and
240, then 108, 94 and 83 refused - came from an ad-hoc tool that was never
committed and does not reproduce, so they are superseded and are not a series
with anything below. The only source of a count from here is
`crates/translation-core/examples/refused_words.rs`, which names the file it
measured, prints its sha256, walks the executable sections, asks the translator
about every word, and reports every refused word with the address it lives at.

The metric is **refused words over the binary**, not refused words in one class.
A class-scoped count is a proxy, and this one read zero while the program was
still blocked: the three-same class closed at 88 of 88 on `busybox-arm64` and the
next refusal was a word outside the class. On that file, sha256
`61781806ad3650b0b9d2b3fc6971e2bffdca967af1a95375abd0578bafff14fb`, 356,715
executable words, 730 are refused (0.20%) across 58 classes, and 80,587 branch
words are not tested because a one-word unit has no branch target. The per-class
breakdown is printed as a section for orientation. Any other number, on any other
file, is a different measurement and has to be labelled as one.

The three-same class itself closed at 88 of 88, having refused 6 when it started:
three `addp v0.16b` (`0x4e20bc00`, `0x4e22bc20`, `0x4e22bc45`), two `uminp
v0.16b` (`0x6e20ac00`, `0x6e22ac20`) and one `orn v0.16b` (`0x4ee01c60`).

## Naming an instruction

A word is named by a disassembler, not by reading a table by eye. The method:
disassemble the exact word with capstone, assemble the resulting text back with
keystone, and require that it produces the same word; then read the manual's
encoding row and check that every fixed field of the row matches the word's
bits. A tool that does not round-trip is a signal that the naming is not settled,
and a row read by eye has produced two wrong mnemonics in one night.

The stop that followed the three-same class was named that way: `0x0e209800`
disassembles to `cmeq v0.8b, v0.8b, #0`, assembles back to `0x0e209800`, and the
manual's row fixes bits 15:10 as `100110`, which is what the word carries. It is
the 8-byte arrangement of a compare against zero, and the engine decoded only the
16-byte one, so the fix is the arrangement and not the comparison.

### When the assembler cannot produce the form

The round-trip is the preferred evidence and the strongest. Keystone cannot
assemble every extension - the LSE atomics, for one - so the standard has a
fallback rather than an exception: two independent disassemblers agreeing on the
text, plus the manual's encoding row matching every fixed field of the word. That
is weaker evidence than a round-trip and is labelled as weaker wherever it is
used. Capstone alone is not enough, and a table read by eye is not evidence at
all.

## The fifth body: `ADDHN`, and what it cost

The four bodies above were the milestone's acceptance set, and this page said it
made no claim about SIMD at large. A corpus run found a fifth: `envz_merge`
translated, then died inside its callee at `0xa44c0`, an FDE start with no
symbol, because that body refused `0x0e214022` at `+0x68` - which capstone reads
as `addhn v2.8b, v1.8h, v1.8h` - and the same word again at `+0x7c`. `SHRN`
already decoded, so the gap was the narrowing add and not the narrowing shift.

The whole three-different-length family is now decoded and lowered: `ADDHN` and
`SUBHN` at opcode `0100`/`0110`, `RADDHN` and `RSUBHN` with `U` set, at every
arrangement the encoding defines (destination elements of 1, 2 and 4 bytes, both
halves of the destination). `size` 11 is a reserved row and the decoder refuses
it inside the branch that would otherwise read it, so no arrangement is invented
for it.

Two things are worth keeping from it. The first is that the earlier diagnosis of
this word as a `MOVI` from arithmetic on the word itself was wrong, and the
disassembly - not the plan - settled it; a plan that survives a contradicting
disassembly is a plan that will be wrong again. The second is a lowering bug the
class test caught and the corpus test could not: the second operand's load was
emitted with the ModRM field for `eax`, so `subhn` added the first source to
itself. The four-arrangement test found it in one run because its expected bytes
come from the manual; the strlen body would have failed as a hang, not as a
number.

Evidence at the head this section is written at: `tests/strlen_narrow_arm64.rs`
runs the corpus bytes and holds both backends to the input's length at four
offsets, and `tests/vector_narrow_arithmetic_arm64.rs` holds every arrangement to
the manual's loop. Before the lowering, the first test failed on word
`0x0e214022` at code offset 104 - the same word and offset the corpus run
reported.
