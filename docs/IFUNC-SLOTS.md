# Ifunc slots: what the loader records, what the engine resolves, and the word that decides

A shared object can defer choosing an implementation until it is loaded. The
`R_AARCH64_IRELATIVE` fixup names a resolver instead of a value: the loader
writes nothing, the resolver runs, and the address it returns is what the slot
holds from then on. glibc uses this for the string routines, which pick a
vectorised implementation at load time.

This page records the three things about that which are easy to get wrong and
expensive to discover: what the capability word is and which bits this engine
sets, the ordering requirement the loader now has, and why the resolution is a
second phase rather than part of the load.

## The capability word, and why it is one constant

Before any resolver runs, the engine writes `ENGINE_HWCAP` into
`_rtld_global_ro`'s hardware-capability word. The resolvers read that word and
branch on it, so **it decides which implementation a slot ends up holding** -
and it has to describe what the engine can run, not what the host CPU can do.
A word that reported the host would select implementations this decoder cannot
translate, and the slot would hold an address that faults on its first call.

`ENGINE_HWCAP` is a single constant in `crates/translation-core/src/guest/elf.rs`,
not a computed value, and it stays a constant: it is the engine's declaration
about itself, and a computed word would drift from what the decoder actually
does.

| bit | name | set here | why |
| --- | --- | --- | --- |
| - | (all zero) | **yes** | Advanced SIMD is mandatory on AArch64, so a zero word does not let the engine opt out of it; every optional extension is withheld because the decoder does not implement it. |

The word moves when the decoder does. The SIMD milestone is the first thing that
will move it, and its acceptance set already names the two implementations these
slots select today and the two addresses `strncpy` calls that cannot be decoded
yet.

## The ordering requirement

**`_rtld_global_ro` must be bound before any resolver runs.** The resolvers reach
it through a `GLOB_DAT` slot and read the capability word from offset `0x70`, so
a resolver that ran before that slot was bound would read whatever the image
held at zero and select on it. Two consequences:

- the load has to follow `DT_NEEDED` to `ld-linux-aarch64.so.1`, because that is
  the object that defines `_rtld_global_ro`. A single-object load of libc refuses
  25 imports for exactly this reason;
- the capability word is written **before** the first resolver executes, not
  during or after.

`LibrarySet::resolve_ifuncs` fails with a named error when the set holds an ifunc
and no `_rtld_global_ro`, rather than running the resolver against a zero word.

## Two phases, and why not one

`LibrarySet::load` maps the objects and applies every fixup it can. It records
each `R_AARCH64_IRELATIVE` as a `PendingIfunc { slot, resolver }` and leaves the
resolver's own address in the slot. `LibrarySet::resolve_ifuncs` then runs each
resolver through the same code map, translator and runtime as any other guest
function, and writes what it returns into the slot in the image, so the next map
sees the resolution.

The split is deliberate. A loader maps and applies; it has no translator and no
guest context, and giving it one would put the loader beside the engine instead
of under it. Running the resolver through the ordinary path also means a
resolver that faults reports in the guest's own language rather than in the
loader's.

Resolution is eager, immediately after the load. A slot still pending when
something calls through it is a state the engine should not have.

## What is measured on the pinned corpus

Against the libc pinned in `scripts/corpus.lock` (the object's own sha256 is
`8ca3645e66bacafe…`):

| what | value |
| --- | --- |
| `memchr`'s slot | `base + 0x1afd40`, resolver `base + 0x9bf40` |
| `strlen`'s slot | `base + 0x1afd48`, resolver `base + 0x9f840` |
| `memchr`'s selection | `base + 0xa2d80` (its candidates are `0xa2d80` and `0xa2e80`) |
| `strlen`'s selection | `base + 0xa4380` (its candidates are `0xa4380` and `0xa44c0`) |

Both selected implementations are Advanced SIMD code the decoder cannot run yet:
`memchr`'s refuses a word at `+0xc` and `strlen`'s decodes but does not lower.
The resolution is correct and the engine cannot yet enter what it chose. Running
them is the SIMD milestone's work.

The test that covers this asserts the object's sha256 first. That is not
decoration: a stale corpus path on a working machine produced a different libc
whose resolvers were at nearby addresses and whose selections looked plausible,
and the digest is what turns that into a failure instead of a number.
