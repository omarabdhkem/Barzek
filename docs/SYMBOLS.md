# Symbol binding

This is the problem statement for v1.1 M2, written before the code. It says what
a library's imports are, what "resolved" means here, what happens when an import
cannot be resolved, and how each case is proved.

## The problem

M1 taught the loader to apply relocations. It also showed the limit of that:
23 of the 1195 fixups in Debian `libc6 2.41-12+deb13u5` arm64, the object
`scripts/corpus.lock` pins, name symbols that `libc.so.6` does not define; the count is
identical in `2.41-12+deb13u6`. They are not mistakes in the object. `libc.so.6`
imports 22 distinct symbols from `ld-linux-aarch64.so.1` and expects the dynamic
linker to hand it their addresses:

```
_dl_argv  _rtld_global  _rtld_global_ro  __rseq_offset  __rseq_size
__pointer_chk_guard  __libc_enable_secure  __stack_chk_guard
__libc_stack_end  __tunable_get_val  __tunable_is_initialized
_dl_find_dso_for_object  _dl_deallocate_tls  _dl_allocate_tls
_dl_allocate_tls_init  _dl_signal_error  _dl_signal_exception
_dl_catch_exception  _dl_rtld_di_serinfo  _dl_audit_preinit
_dl_audit_symbind_alt  __tls_get_addr
```

M1 refuses every one of them, which is the right answer for M1 and a dead end
for a real library. A loader that cannot bind an import cannot load anything
that was built the normal way.

Binding is also not the end of it. On AArch64 a call to an imported function goes
through a PLT stub (`adrp`, `ldr`, `br x16`), so the bound address is only useful
once `BR` and a `BL` that leaves the body are allowed. That is v1.1 M3, and this
milestone deliberately stops short of it.

## What a library says it needs

Two tables, both in `PT_DYNAMIC`:

- `DT_NEEDED` entries name the sonames the object needs, in order, as offsets
  into `.dynstr`. `libc.so.6` names `ld-linux-aarch64.so.1`.
- The version-need table (`.gnu.version_r`, reached through `DT_VERNEED`) names,
  for each imported symbol, which object and version supplies it. That is what
  lets a refusal say *where* the symbol was expected from instead of only that it
  is missing.

## What "resolved" means

An imported symbol is resolved when some object the loader has actually loaded
defines it, and the fixup is bound to that object's copy: `S = base_of_defining_object + st_value`.

The rules, in order:

1. **The defining object is the object the relocation is in.** That is M1 and it
   is unchanged: a `GLOB_DAT`, `JUMP_SLOT` or `ABS64` whose symbol this object
   defines is bound to `B + st_value`, unless the definition is `STB_GNU_UNIQUE`,
   which is refused rather than bound. That exception holds for a definition in
   this object as much as for one in another, and rule 2 gives the reason.
2. **Otherwise the defining object is one the loader loaded for this one.**
   Dependencies are loaded from `DT_NEEDED`, by soname, from a directory the
   caller names, before any relocation is applied, and the symbol is looked up in
   them in load order. Weak symbols (`STB_WEAK`) that no object defines resolve to
   zero, which is what the ABI says they mean; strong symbols do not.

   A definition in another object counts only when it takes part in dynamic
   lookup: global or weak binding, and default or protected visibility. A hidden or
   local definition of the same name in another object does not satisfy an import.
   Binding to one would produce a wrong program silently instead of a refusal, which
   is the failure mode this milestone exists to remove.

   A `STB_GNU_UNIQUE` definition is refused rather than bound, and the refusal
   names the symbol. Unification is a process-wide rule: the loader keeps
   one instance of such a symbol for every object in the process, and makes it
   visible even when the object declares it hidden. This loader does not implement
   that, and binding the first definition it finds would approximate it, so it
   refuses instead. The first library that needs one gets a named refusal, and
   implementing unification properly is a milestone with a reason rather than a
   surprise.
3. **Otherwise the load fails.** The error names the symbol and the relocation
   offset, and the soname it was expected from when the version-need table names
   one, for example:

```
undefined symbol `__stack_chk_guard`, needed from ld-linux-aarch64.so.1, at relocation offset 0x<offset>
```

The offset is the place of the relocation in the object, so it differs from one
object and one relocation to the next: the line above shows where it goes rather
than quoting a number from one build.

The soname appears when the version-need table names one, because that table is
the only thing in the object that says which object was expected to supply a
symbol. When it does not, the refusal names the symbol and the offset and says
nothing about an object it has no way to know.

Never zero for a strong import. A zero in a `GOT` slot is an address that jumps
nowhere, and a zero in a data slot is a pointer to the start of nothing; both
turn a missing dependency into a crash far from its cause.

## What this milestone does not do

- **No search path guessing.** The caller names the directory dependencies are
  loaded from. Nothing is read from `LD_LIBRARY_PATH`, `/etc/ld.so.cache`, or the
  host's own library directories: this loader runs guest objects, and the host's
  libraries are not guest objects.
- **No `RPATH`/`RUNPATH`.**
- **No version matching.** The version-need table is read to name the expected
  object in an error, not to enforce symbol versions. Two objects exporting the
  same symbol at different versions are not distinguished.
- **No lazy binding, no `dlopen`, no init/fini calls.** Constructors stay out.
- **No transitive loading beyond one level of `DT_NEEDED` per object**, except
  that a dependency's own `DT_NEEDED` is followed too, with a cycle guard and a
  depth limit.

## How it is proved

1. **Two synthetic objects.** A provider that defines a data symbol and a
   function, and a consumer that imports both through `GLOB_DAT` and `JUMP_SLOT`.
   The consumer loads with the provider, and the fixups equal the provider's
   `base + st_value`, computed independently in the test.
2. **A refusal test.** A consumer whose import no loaded object defines fails,
   and the message names the symbol and the soname. A test that only asserts an
   error passes on a loader that refuses everything.
3. **A weak import** resolves to zero and does not fail.
4. **A real object, classified.** `libc.so.6`'s 22 imports are counted, and the
   report says how many resolve against the objects available and what each
   unresolved one names. All 22 come from `ld-linux-aarch64.so.1`, and what
   happens to them is a property of the directory rather than of the object, so
   both of these are the expected result:

   - **With the linker in the directory,** all 22 bind to the linker's own copies
     and the object's imports resolve. The linker is a loaded object like any
     other: `libc.so.6` names `ld-linux-aarch64.so.1` in its `DT_NEEDED`, and when
     that object is in the directory the caller named, its definitions are the
     ones a lookup finds, which is what the ABI says and what the object asks for.
   - **With `libc.so.6` alone in an empty directory,** none of the 22 resolve, and
     each is refused by name with `ld-linux-aarch64.so.1` as the object it was
     expected from.

   The count and the names do not change between the two. What changes is whether
   the object that defines them is in the directory. Debian's `libc6` arm64
   package ships `ld-linux-aarch64.so.1` beside `libc.so.6`, so an extraction of
   that package is the first case, not the second, and a result written as though
   the linker were absent is a result about one directory.

   The classification is the evidence here, not a load. `libc.so.6` still stops at
   its 14 `TLS_TPREL64` relocations, refused by name exactly as M1 left them;
   binding their symbols is not this milestone, and TLS is M5.

   The test that counts the 22 returns without asserting anything when `/tmp/libc6`
   is not on the machine, and no workflow extracts the corpus there, so the number
   is what a run with the corpus reports rather than something CI proves.
5. **No regression.** The M1 relocation tests, the differential suite and the
   coverage numbers are unchanged.
