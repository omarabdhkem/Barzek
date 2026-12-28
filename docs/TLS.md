# Thread-local storage, the models the corpus uses (v1.1 M5): problem statement

**Written 26 December 2026.** Where the work stands is the M5 row of `docs/ROADMAP.md`;
that table owns state and this page does not restate it. What this page owns is the problem:
what a thread-local is as the guest sees it, what the corpus actually carries, what the tree
does at `e672239`, what each half of the criterion needs, and what M5 deliberately leaves
out.

**Every count here carries the command that produced it and the commit it was run at.**
Counts another page owns are cited, not repeated: `docs/RELOCATIONS.md` owns the 1,195
fixups, 1,156 applied and 39 refused, and its refusal table; `docs/ROADMAP.md` owns the
per-library relocation table, libc's 14 `TLS_TPREL64` and libstdc++'s 3 `TLSDESC` included.
The counts below are the planner's own, run at `e672239`, and are additions to those tables
rather than copies of them.

## The problem in one paragraph

A thread-local variable is not addressed by its own address. It is addressed as a
displacement from a thread pointer the runtime supplies, and the guest reads that pointer
with `mrs ..., tpidr_el0`. That makes three things the milestone has to build: a thread
pointer that means something, a block of guest memory per thread holding each object's
`.tdata` and `.tbss`, and a way for a `TLSDESC` descriptor to answer with an offset.

## Where the placement stands, as of 28 December 2026

The loader places each object's thread-local block and applies `R_AARCH64_TLS_TPREL64`
as that block's offset plus the entry's addend. **The placement is self-consistent and
the bias is unverified.** Self-consistent means the fixups and the block agree with each
other: the offset the loader writes and the offset it says the block starts at are the
same number, so a reader of the loader cannot find them disagreeing. It does not mean the
number is the one a real AArch64 thread would use, because the sign and the origin of the
offset relative to the thread pointer are a property of the C library's own setup, not of
this loader, and nothing in this tree establishes them.

What that costs if it is wrong: every thread-local access lands in the wrong slot, with no
fault and no visible symptom until a value read back is wrong. That is why the piece does
not land on `main` alone.

What would settle it, in the order they were tried:

1. A real initial-exec access compiled by an aarch64 toolchain and disassembled. No
   toolchain on this machine.
2. The placement read out of the pinned libc's own `__libc_setup_tls`. The pinned object
   carries no `.symtab`, no `.gnu_debugdata` and no `__libc_setup_tls` string, so the
   function cannot be identified in it by name.
3. The debug file Debian publishes for the same version, `libc6-dbg`, matched by build-id
   before a single instruction is read out of it. **Fetched and closed, 28 December 2026.**
   `scripts/corpus.lock` pins these objects from `dists/trixie/main/binary-arm64`, and that
   index still serves exactly the pinned `libc6`: `2.41-12+deb13u5`, SHA-256
   `0966fc3d...`, the same value the lock records, so the corpus has not drifted from the
   suite. `libc6-dbg` for the same suite and version was taken by its stanza's `Filename`
   and its SHA-256 verified against the index (`20256aff...`). Its 273 debug files all
   carry readable build-ids and none of them is the pinned libc's
   `de434b6a...`; the package carries no file named `libc.so.6` at all. So the debug
   package does not cover libc itself in this suite and version, and this route is closed
   rather than untried.

Until one of those is done, the claim this page makes is the one in bold above and no
stronger.

## What the corpus carries

The five objects `scripts/corpus.lock` pins, extracted from their `.deb`, in one directory
under the names the lock gives them:

```sh
for lib in libc.so.6 libz.so.1.3.1 libsqlite3.so.0.8.6 libssl.so.3 libstdc++.so.6.0.33; do
  echo "== $lib"
  readelf -rW "$lib" | awk '/R_AARCH64_TLS/ {print $3}' | sort | uniq -c
  readelf -lW "$lib" | awk '/^  TLS/ {print "  PT_TLS filesz", $5, "memsz", $6, "align", $8}'
done
```

```text
== libc.so.6
     14 R_AARCH64_TLS_TPREL64
  PT_TLS filesz 0x000028 memsz 0x000098 align 0x10
== libz.so.1.3.1
== libsqlite3.so.0.8.6
== libssl.so.3
== libstdc++.so.6.0.33
      3 R_AARCH64_TLSDESC
  PT_TLS filesz 0x000000 memsz 0x000020 align 0x8
```

Three readings, and the first one is the one the refusals rest on:

- **Two TLS relocation types appear in the corpus, and only two.** The loop prints every
  `R_AARCH64_TLS*` type each object carries, so a third would print here: `TLS_TPREL64` in
  libc and `TLSDESC` in libstdc++, and nothing else. No object carries `TLS_DTPMOD64`,
  `TLS_DTPREL64`, the `TLSLE_*` pair or the `TLSIE_*` set. That is what makes refusing
  local-exec and general-dynamic by name a complete answer for this corpus rather than a
  hole in it, and it is a fact about the five pinned objects, not about ARM64 in general.
- **Two objects need a block, three need none.** libc has 0x28 bytes of initialized
  thread-local data and 0x98 bytes in memory, 16-byte aligned; libstdc++ has none
  initialized and 0x20 in memory, 8-byte aligned. zlib, sqlite and libssl carry neither a
  TLS relocation nor a `PT_TLS` segment, so nothing in them needs a thread pointer at load
  time.
- **The segment is the whole extent the offsets point into.** libc's `.tdata` is 0x28 bytes
  at 0x1ad080 and its `.tbss` is 0x68 at 0x1ad0b0, so the 0x98 `memsz` is those two with 8
  bytes of alignment padding between them; libstdc++'s `.tbss` is 0x20 and it has no
  `.tdata`. `readelf -SW` on either object prints those lines.

What the relocations name:

```sh
readelf -rW libc.so.6 | grep TLS
readelf -rW libstdc++.so.6.0.33 | grep TLSDESC
```

```text
00000000001afd58  0000000000000406 R_AARCH64_TLS_TPREL64                     8
00000000001afd60  0000000000000406 R_AARCH64_TLS_TPREL64                     38
00000000001afd68  0000000000000406 R_AARCH64_TLS_TPREL64                     50
00000000001afd70  0000000000000406 R_AARCH64_TLS_TPREL64                     70
00000000001afd78  0000000000000406 R_AARCH64_TLS_TPREL64                     88
00000000001afd80  0000000000000406 R_AARCH64_TLS_TPREL64                     90
00000000001afd90  0000000000000406 R_AARCH64_TLS_TPREL64                     18
00000000001afda0  0000000000000406 R_AARCH64_TLS_TPREL64                     8
00000000001afdb0  0000000000000406 R_AARCH64_TLS_TPREL64                     30
00000000001afe08  0000000000000406 R_AARCH64_TLS_TPREL64                     64
00000000001aff40  0000000000000406 R_AARCH64_TLS_TPREL64                     0
00000000001affe0  0000000000000406 R_AARCH64_TLS_TPREL64                     20
00000000001afff0  0000000000000406 R_AARCH64_TLS_TPREL64                     10
00000000001aff10  000005c900000406 R_AARCH64_TLS_TPREL64  0000000000000048 __libc_dlerror_result@@GLIBC_PRIVATE + 0
```

```text
00000000002621b0  0000012800000407 R_AARCH64_TLSDESC      0000000000000018 _ZSt15__once_callable@@GLIBCXX_3.4.11 + 0
00000000002621c0  0000179200000407 R_AARCH64_TLSDESC      0000000000000010 _ZSt11__once_call@@GLIBCXX_3.4.11 + 0
00000000002621a0  0000000000000407 R_AARCH64_TLSDESC                         0
```

Thirteen of libc's fourteen name no symbol, and with no symbol the addend is the offset:
0x0, 0x8 (twice), 0x10, 0x18, 0x20, 0x30, 0x38, 0x50, 0x64, 0x70, 0x88 and 0x90. The
fourteenth names `__libc_dlerror_result`, whose value in the block is 0x48 and whose size is
8; its addend is 0, so `S + A` is 0x48. The 0x90 belongs to the entry at 0x1afd80, which
names no symbol, and 0x90 is the last 8 bytes of the 0x98-byte segment. Every one of the
fourteen lands inside libc's own block and nowhere else: the largest is 0x90, the smallest
0x0. Two of libstdc++'s three descriptors name `std::__once_callable` and
`std::__once_call`; the third names nothing and is the local descriptor the roadmap's M5
section already describes.

The guest side, which is the half that decides whether a thread pointer that reads as zero
is a wrong answer or a crash:

```python
import re, subprocess
MRS, MSR = 0xd53bd040, 0xd51bd040          # mrs/msr Xt, TPIDR_EL0, Rt in bits 0-4
for lib in ['libc.so.6','libz.so.1.3.1','libsqlite3.so.0.8.6','libssl.so.3','libstdc++.so.6.0.33']:
    data = open(lib,'rb').read()
    text = subprocess.run(['readelf','-SW',lib],capture_output=True,text=True).stdout
    reads, writes = set(), set()
    for line in text.splitlines():
        m = re.match(r'\s*\[\s*\d+\]\s+\S+\s+\S+\s+([0-9a-f]+)\s+([0-9a-f]+)\s+([0-9a-f]+)\s+\S+\s+(\S*)', line)
        if not m: continue
        addr, off, size, flags = int(m.group(1),16), int(m.group(2),16), int(m.group(3),16), m.group(4)
        if 'X' not in flags or not size: continue
        blob = data[off:off+size]
        for i in range(0, len(blob)-3, 4):
            w = int.from_bytes(blob[i:i+4],'little')
            if w & 0xffffffe0 == MRS: reads.add(addr+i)
            if w & 0xffffffe0 == MSR: writes.add(addr+i)
    funcs = {}
    for line in subprocess.run(['readelf','-sW',lib],capture_output=True,text=True).stdout.splitlines():
        f = line.split()
        if len(f) < 8 or f[3] != 'FUNC' or f[6] == 'UND': continue
        try: value, size = int(f[1],16), int(f[2],16)
        except ValueError: continue
        if size: funcs[f[7].split('@')[0]] = (value, size)
    hit = sum(1 for v,s in funcs.values() if any(v <= a < v+s for a in reads))
    print(f"{lib}: mrs {len(reads)} msr {len(writes)} exported_FUNC {len(funcs)} functions_with_a_read {hit}")
```

```text
libc.so.6: mrs 1472 msr 0 exported_FUNC 2683 functions_with_a_read 1054
libz.so.1.3.1: mrs 0 msr 0 exported_FUNC 88 functions_with_a_read 0
libsqlite3.so.0.8.6: mrs 0 msr 0 exported_FUNC 1408 functions_with_a_read 0
libssl.so.3: mrs 0 msr 0 exported_FUNC 604 functions_with_a_read 0
libstdc++.so.6.0.33: mrs 5 msr 0 exported_FUNC 4542 functions_with_a_read 15
```

- **The reads are concentrated in the two objects that carry TLS relocations, and the
  count is per exported function.** 1,054 of libc's 2,683 exported functions contain at
  least one read, and 15 of libstdc++'s 4,542. A function counts once however many reads it
  contains, the count is per symbol name, and a read outside every exported symbol's range
  counts for none of them: libc carries 1,472 reads in its executable sections and the
  functions above account for a subset of them.
- **Nothing in the corpus writes the register.** `msr tpidr_el0` is 0 in all five, so
  whatever the thread pointer is, the runtime sets it and the guest only reads it. A
  fixture that sets the pointer for itself would be the first code in the corpus to write
  it, and would need a decode path that does not exist (below).

The function-level count of functions blocked *on* the thread pointer is not on this page.
The report classifies the cause (`CAUSE_THREAD_POINTER`, "thread pointer access (MRS
TPIDR_EL0)", in `crates/proxy-bridge/examples/real_coverage.rs`), and none of the pages that
would own a count mentions it:
`grep -rn -i 'thread pointer' docs/COVERAGE.md docs/CLAIMS.md docs/SCOREBOARD.md docs/ROADMAP.md`
prints nothing, while `docs/RELOCATIONS.md`'s refusal row is where the phrase does appear.
Producing the count is a run of `scripts/blocker-report.py` at a named commit, and this page
does not have one to cite.

## The two models, and what each asks of the engine

**Initial exec.** The psABI defines `TPREL(S+A)` as "the offset from the current thread
pointer (TP) of the thread local variable located at offset `A` from thread-local symbol
`S`" (`aaelf64`, "TLS relocations"), and `R_AARCH64_TLS_TPREL` as writing that operation
into the place. So the value written into a GOT slot is not an address. It is a
displacement, and the guest adds it to what it reads from `TPIDR_EL0`. For a symbol in the
static TLS block the offset is thread-independent, which is glibc's own statement of it:
the comment above `_dl_tlsdesc_return` says "the offset is the same for all threads". What
the engine must therefore own is a block per thread, each object's segment copied into that
block at a position fixed at load time, and a thread pointer such that pointer plus
displacement lands on the variable. Which position the engine chooses is its own decision,
and the one thing the decision must satisfy is that the value it writes and the pointer the
guest reads agree; libc's fourteen addends all lying inside libc's own extent is what makes
that a choice about placement rather than a computation over foreign symbols.

**TLSDESC.** The psABI defines the descriptor as "a consecutive pair of pointer-sized
entries in the GOT ... The first entry holds a pointer to the variable's TLS descriptor
resolver function and the second entry holds a platform-specific offset or pointer", and
then says the details are "beyond the scope of this specification". The convention the
engine has to implement is therefore not in the psABI; it is glibc's, and it is stated in
glibc's own headers: `struct tlsdesc { ptrdiff_t (*entry)(struct tlsdesc *); void *arg; }`
(`sysdeps/aarch64/dl-tlsdesc.h`), the entry is called with the descriptor's own address in
`x0` and returns the offset in `x0`, and the resolved form for a static offset is
`ldr x0, [x0, #8]; ret` (`_dl_tlsdesc_return` in `sysdeps/aarch64/dl-tlsdesc.S`). The
guest reaches the entry with a `blr`, which is why this half is not free of the indirect
call the call milestone builds.

## What the tree has at this commit

- **The thread pointer is the constant zero.** `SystemRegister::value` in
  `crates/translation-core/src/arm64.rs` returns 0 for `ThreadPointerEl0` and
  `ThreadPointer2El0`, and its doc comment gives the reason: they are software-defined and
  nothing in the subset writes them. The differential fixture `read-system-register-zero`
  pins that as a result, so changing it is a change to a tested answer, not a new case.
- **Only `MRS` is decoded.** `Arm64Instruction::ReadSystemRegister` has no write
  counterpart in the subset, so a guest cannot set its own thread pointer. Per the count
  above nothing in the corpus wants to; a fixture that sets its own would need the decode
  path, and that is a decision for the milestone rather than a free step.
- **`PT_TLS` is never read.** `crates/proxy-bridge/src/elf.rs` walks program headers for
  `PT_LOAD` and `PT_DYNAMIC` and no other type, so a TLS segment's bytes are never loaded
  and there is no block for an offset to point into.
- **The relocation is refused by name.** `R_AARCH64_TLS_TPREL64` produces a refusal naming
  the kind and the offset, and the relocation belongs to this milestone: `docs/ROADMAP.md`'s
  M5 row and `docs/RELOCATIONS.md`'s refusal table both assign TLS to M5, and the constant's
  doc comment in `elf.rs` says the same.
- **Guest memory is not host memory.** `GuestMemory`'s own doc comment says "guest addresses
  are integer offsets; no guest value is converted into or dereferenced as a host pointer",
  and `docs/ROADMAP.md`'s ground rule 3 says guest memory is "virtual and never a host
  pointer". The host's own thread pointer is therefore not available to the guest even in
  principle: the block has to be a region in guest memory, and `mrs tpidr_el0` has to
  return a guest address.

## The criterion, and what each half needs

The bar is the pass criterion in `docs/ROADMAP.md`'s "v1.1 M5" section, and it is quoted
there rather than here. Read it as three claims that fail separately: a load, a descriptor,
and a value that survives a call.

**The load.** `libstdc++` loads with no refused fixup of a type the sequence covers. With
the refusal set above, the check is a load of the pinned object, whose digest the lock
carries, and an assertion that no refusal names a TLS type. It is the half that needs
`PT_TLS` and `TLSDESC` and nothing about calling anything, which is why it can pass before
the descriptor half does.

**The descriptor.** A function that reads and writes a thread-local through a `TLSDESC`
descriptor returns what `qemu-aarch64` returns for the same inputs. The fixture carries its
own descriptor in its own data and reaches it with the sequence the psABI's relaxation
relocations mark: a load of the entry word, the descriptor's address in `x0`, and a `blr`.
The quantity compared is the value read back and the exit status, not the register file
after the call.

**The initial-exec value.** A guest that reads and writes a thread-local through the
initial-exec model observes its own value, and the value survives a call boundary. The
fixture stores through the offset, calls a function that loads through the same offset, and
exits with a status that says whether the value came back. The call boundary is the part
that a per-function model cannot fake: the callee is a second body with its own translation
unit and the same thread pointer.

## Where the evidence runs out

- **The descriptor's calling convention is glibc's, not the psABI's.** The psABI says so
  itself, and this page cites glibc for the convention. An object built for a runtime that
  uses a different descriptor convention would need its own evidence, and none is offered
  here.
- **The descriptor half compares a value, not a step.** If the engine satisfies the
  descriptor with a host stub it recognises while the fixture carries a resolver in guest
  code, the two sides run different code at that one step. The compared quantity is the
  offset each arrives at and the value read back, and the page says that instead of
  claiming the step is identical. Whether the fixture can carry a guest resolver at all
  depends on the indirect call, which is the call milestone's, not this one's.
- **The fixture's own thread pointer setup is unverified here.** A static fixture under
  `qemu-aarch64` gets whatever the emulator sets up, and this page does not establish what
  that is. The route that makes both sides start from the same value is a fixture that sets
  the pointer itself, which needs the write path the subset does not have. Whichever route
  the milestone takes, the fixture's expected value has to be produced under qemu before it
  is used as an oracle, not assumed.
- **The function-level cost of a wrong thread pointer is unmeasured.** The corpus counts
  above say how much code reads the register; no page says how many functions that read
  stops from lowering, and the cause the report already classifies has no recorded count.

## What M5 deliberately does not cover

Passing this milestone does not mean TLS is finished, and the page says so rather than
leaving it to be discovered.

- **Local exec and general dynamic are refused, not implemented.** The `TLSLE_*` pair and
  general-dynamic through a `__tls_get_addr` call are refused by name. The corpus carries
  neither, so for this corpus the refusal is the whole answer; for another corpus it is a
  named gap rather than a silent one.
- **Dynamic TLS offsets are out of scope.** A descriptor whose resolver needs
  `__tls_get_addr`, the dynamic thread vector and a module id is the dynamic path, and M5
  does not build it. The static block is what the corpus's two models need.
- **A resolver that is guest code inside the loaded object is M5b's.** M5's descriptor can
  be answered by a stub the engine recognises. `libc.so.6`'s two `IRELATIVE` resolvers
  cannot, which is the reason M5b exists and comes after.
- **TLS destructors and constructors are neither model's.** `__cxa_thread_atexit_impl` and
  the destructor list a thread runs at exit are not in this milestone, and constructors are
  not implemented at all in this tree: `elf.rs`'s module comment says so.
- **Threads themselves are a separate question.** The criterion asks that a thread-local
  hold its own value and survive a call; it does not ask how many guest threads the engine
  runs, and this page does not claim a number for that.

## What would make this page wrong

- **A third TLS relocation type in the corpus.** The loop at the top prints every type each
  object carries; a new one would appear there and the refusal set would stop being
  complete.
- **An offset that is not thread-independent.** glibc's comment is the evidence for the
  static case; a fixture run under two thread pointers that disagreed would falsify the
  model this page describes, not just the implementation.
- **A descriptor convention that is not glibc's** in the runtime the fixtures are compared
  against, which would make the comparison measure two different mechanisms.

## References

- `aaelf64`, "TLS relocations" (`TPREL(S+A)`, `GTLSDESC(S+A)`), "Initial Exec thread-local
  storage model", "Local Exec thread-local storage model", "Thread-local storage
  descriptors" and the dynamic relocation table rows 1030 and 1031.
- glibc `sysdeps/aarch64/dl-tlsdesc.h`, `struct tlsdesc`.
- glibc `sysdeps/aarch64/dl-tlsdesc.S`, `_dl_tlsdesc_return` and its comment on the static
  offset.
- [`RELOCATIONS.md`](RELOCATIONS.md), the refusal table and the fixup arithmetic.
- [`ROADMAP.md`](ROADMAP.md), "v1.1 M5: thread-local storage, the models the corpus uses",
  and the milestone row that owns state.
- [`ORACLE.md`](ORACLE.md), the `qemu-aarch64` route and what it can and cannot compare.
- [`TRANSLATION_MODEL.md`](TRANSLATION_MODEL.md), what a translated body is.
