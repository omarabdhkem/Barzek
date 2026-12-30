# Lazy body discovery

A design, not an implementation. What a code map does when a guest branches to an address it has
no body for, why the answer is to discover a body there rather than to refuse, and what has to be
true for a map that grows at run time to stay honest.

## Why

A code map is built from what an image names about itself: its symbols and its unwind tables.
glibc static binaries name plenty - Debian's `busybox-static` has 1,796 FDE ranges and the map
holds 23,518 bodies. musl static binaries name almost nothing: Alpine's `busybox.static` carries
20 FDE ranges in `0x2e8` bytes of table, and a 6.1K program built against the same libc has one.

The obvious fallback is a linear sweep of the executable segment from the entry point, following
direct branches and calls. **It was measured on 31 December and it does not work:**

| binary | bodies found | words decoded | of the segment |
| --- | --- | --- | --- |
| Alpine `busybox.static` (musl, 1,092,936-byte segment) | 72 | 722 | 0.26% |
| Debian `busybox-static` (glibc, control, 1,777,866-byte segment) | 9,505 | 101,099 | 5.7% |

Of the 72, thirty ended at a `ret` and one at an indirect branch, and the sweep stepped over no
undecodable words: it ran out of directly-reachable code rather than breaking. Everything else in
a musl static program is behind a pointer - `main` handed to `__libc_start_main`, the applet
table, `atexit` handlers, `__init_array`. A static sweep cannot see through a pointer. A running
program can: it takes the branch, and the target is a fact rather than an inference.

So the mechanism is **discovery at the branch target**: when the guest branches or calls to an
address the map has no body for, decode a body there and enter it. The runtime already detects
exactly that case and refuses it by name, so the refusal is the hook - the change is what happens
instead of refusing.

The sweep is still worth having as an **optimisation** for an image with no symbols whose code is
mostly directly reachable, where it found 9,505 bodies on the glibc control. It is not the musl
path and it should not be filed as one.

## What a body ends at

A discovered body has no declared length, so its end has to be decided as it is decoded. It ends
at whichever of these comes first:

1. **A terminator** - `ret`, `b`, `br`, `blr`, a trap. The same rule every declared body already
   follows.
2. **An address that is already a known body start.** Reaching one means the decode has overrun
   into another body, and the overlap is the end. This is also what makes discovery idempotent:
   the second discovery of the same target meets the first body and stops.
3. **A word the decoder refuses.** The body ends at the last word that decoded. **If the very
   first word refuses, the target was not code: refuse it there and create nothing.** An empty
   body would be a map entry claiming that a data address is code, which is worse than the
   refusal it replaced.
4. **A hard cap on length: 4,096 words.** Generous for a basic-block chain, finite, and written
   down so the number is a decision rather than a drift. A body that reaches the cap ends there
   and the census records it as *capped* rather than complete - a body that ran to the cap is
   evidence that something is wrong with the target, not evidence that the body is long.

   **And the cap is enforced at execution, not only used by the discoverer.** A body that reached
   the cap has no valid end: if execution runs past it, it faults rather than falling through
   into whatever bytes follow. Discovery without that is silent corruption dressed as progress -
   the body would be entered, its tail would run, and the run would continue into data with
   nothing recording that the boundary was invented. The cap is a property of the body, carried
   with it, and the runtime is what enforces it.

## What the map must be able to say

**A discovered body is discovered, not declared.** Every body the map holds today comes from
something that named it. A discovered one did not, and the difference has to be in the record
rather than in a comment:

```rust
enum Provenance {
    /// A symbol or an FDE named this address. The image says this is a body.
    Declared,
    /// The guest branched here and nothing named it. The run says this is code.
    Discovered { cap_hit: bool },
}
```

The next person to build a map, dump it, or reason about coverage needs to know which bodies are
authoritative and which are inferred, because a coverage number over discovered bodies is a
measurement of where the program went, not of what the image contains.

**Discovery is idempotent.** The same target discovered twice is the same body, and a target
inside an already-known body is the overlap case in end condition 2, not a second entry. The map's
existing invariant - every address names at most one body - survives unchanged.

## Where the bytes come from

The design is not complete without this, and the obvious answer is wrong. A declared body's bytes
come from the image: `code_map_for` copies them out of the loaded ELF at load time. A discovered
body cannot - the case that motivates discovery is a target inside the executable segment that no
region covers, so there is no region in the map to slice, and the image is the wrong source anyway
for a guest that has rewritten its own code.

**A discovered body is decoded from the guest's own memory**, at the address the branch named,
read through the memory the run is already holding. `GuestMemory::read_width(address, 4)` gives the
words, and `GuestMemory::regions()` bounds the read: the body may not run past the end of the
region the target falls in, whatever the cap says. That has three consequences worth stating:

- The bytes are the guest's live bytes, so a body discovered after the guest rewrote that code is
  the rewritten code. Discovery is correct in the presence of self-modifying code by construction,
  which is the one place gap 0 gets easier rather than harder.
- A target in no region at all - outside every mapping the guest was given - is still a refusal.
  Discovery does not invent memory; it only reads what the guest already has.
- The translator's input for a discovered body is a `Vec<u8>` assembled from those reads, so
  `translate` and everything below it is unchanged: the same decoder, the same lowering, the same
  cache key shape, with the entry offset taken as the guest address rather than an ELF offset.

## Where the mutability lives

`CodeMap` is immutable once built and `TranslationRuntime` owns it by value. That stays true.
Discovery goes in an **overlay**: a second table consulted after the declared map, holding only
discovered bodies, with the same no-overlap rule against both tables. The overlay is reached on a
miss and only on a miss - a target nothing declared - which is already the rare path, so the
second lookup costs nothing that matters.

The alternative - mutating the map - would break the property that makes the map trustworthy:
that it is a snapshot of what the image says. A reader who takes a map and counts its bodies
should get the image's answer, not a number that depends on what happened to run.

**The overlay is its own type, not a field of `TranslationRuntime`.** "What the image says" and
"what the run found" are two objects with two lifetimes, which is the distinction `Provenance`
exists to carry; a field inside the runtime hides that distinction, and a named type keeps it
visible. A census that wants to hold both is the test of whether they are separate things, and it
is.

## The overlap question

*What happens when a lazily discovered body turns out to overlap a declared body?* Both orders
occur, and the rule is the same in both:

- **Discovered first, declared later** (the case a musl image grows a symbol table, or a second
  map is built from the same image with more information): the declared body wins. The discovered
  body is dropped, and any address that was being entered through it now enters the declared body.
  Nothing is lost that the image can account for, and the alternative - keeping a run's inference
  ahead of the image's statement - is exactly backwards.
- **Declared first, discovered later**: discovery never happens, because end condition 2 stops
  the decode at the declared body's start, and a target *inside* a declared body is not a
  discovery at all. It is the `NoBodyAtAddress` refusal that exists today, and it stays a
  refusal: the image says the address is not a body start, and the run cannot overrule that.

So the asymmetry is deliberate: **a declaration always beats a discovery, and a discovery never
splits a declaration.** The one case that stays open is a target inside a declared body that is
genuinely an entry point the image did not name - which is the `envz_merge` shape, and that is
solved at map-building time by naming branch targets as bodies, not here.

## Invalidation

The map is now mutable at run time, which makes gap 0 (nothing invalidates the code cache) harder
rather than easier: a guest write to code has to drop the discovered bodies whose ranges it covers
as well as the declared ones, and the discovered ones are the harder half because nothing outside
the run knows they exist.

This design does not implement the drop. It says where it goes: **invalidation is a range
operation over both tables**, declared and discovered, and the discovered table is dropped by
guest range exactly as the cache is. A discovered body is also never written to the persistent
cache: that cache is keyed by an ELF digest and an entry offset, and a discovered body has no
image to digest - it is a property of a run, and it must not outlive it.

## What this does not do

- It does not find bodies the program never reaches. A lazily built map is a record of where the
  program went; that is its virtue for an emulator and its limit for a census.
- It does not make a bad target safe. A target inside data decodes until a terminator or the cap,
  and the `UDF` change makes the words that are not instructions trap at execution rather than
  refuse the body. The cap bounds the discovery and traps at execution; between them, a bad target
  costs a fault rather than a silent run into data.
- It does not remove the need for the sweep on images where it is cheap and effective.

## What a second run looks like

A later run of the same image may discover a different set of bodies, because the program went
somewhere else. **That is correct behaviour and must not be made to look like a cache
inconsistency.** It follows from the same reasoning that keeps discovered bodies out of the
persistent cache: that cache is keyed by an ELF digest and holds what the image determines, while
a discovered body is determined by a run. Two runs disagreeing about discovered bodies is the
mechanism working, not a defect - and it is said here because someone will otherwise file it as a
bug and "fix" it by pinning one run's discoveries into the image's cache.

## Decided

1. **The overlay is its own type**, wrapping `CodeMap` rather than living in a field of
   `TranslationRuntime`, so that "what the image says" and "what the run found" have separate
   objects and separate lifetimes.
2. **A capped body is entered**, because entering it is the only way to learn whether the run
   needed the rest of it - and the cap traps at execution, so the body cannot run past its
   invented end.
3. **Coverage excludes discovered bodies and the census reports them as their own number.** "How
   much of the image" and "how much the run reached" are both worth knowing and are never added
   together: one number that mixed them would move every time a program took a different path,
   and the coverage figure would stop meaning anything.
