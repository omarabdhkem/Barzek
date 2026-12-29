# Step 4: the translated code reads the library's address at run time

Working note for the branch `step4-runtime-address`. It exists so the next run
picks the work up instead of re-deriving it, and so a reader can tell us a site
is missing before a run is spent on it.

## The test, and its red

`crates/translation-core/tests/translation_is_address_independent.rs` translates
the fixture's `load_const` (`adr x0, #0x560; ldr x0, [x0]; ret`) at
`0x1_0000_0000` and at `0x1_1000_0000` and requires the emitted bytes to be equal.

Red at `36571d3`:

```
the translation of one function differs between two addresses: byte 531 of 2423:
a [b8, 60, 05, 00, 00, 01, ...]
```

`b8` is `mov eax, imm32`, carrying `0x01000560` - the address the `adr` resolves
to. The second translation carries `0x01100560` in the same place.

## The sites that bake an address in

Every one of these emits `mov_imm64` with an absolute guest address, so the bytes
change with the address the block was compiled for. Line numbers are at
`36571d3`; the function names are the durable part.

| site | where | what it emits today | what it needs |
| --- | --- | --- | --- |
| `Adr` | `translator.rs:2655-2665` | `guest_address + offset + immediate` | base + `(offset + immediate)` |
| `Adrp` | `translator.rs:2666-2674` | page of `guest_address + offset`, plus immediate | base + page-offset + immediate |
| dispatched call | `translator.rs:2519` in `emit_dispatched_call` | the callee's absolute address into `Outcome.next` | base + `(target - guest_address)` |
| branch target | the branch lowering that writes a guest target | absolute target | base + relative offset |
| call return address | `translator.rs:3374`, `:3405` | `X30` = absolute return address | base + relative offset |
| exception PC | `translator.rs:3190` (trapping `svc`) | `current_pc` | base + offset |
| recorded PC | `translator.rs:5000` in `record_register_slot` | `current_pc` for the SP/register write ring | base + offset |

The encoder holds the address in `guest_address` (`translator.rs:2314`) and the
instruction's own address in `current_pc` (`:2324`, set at `:2630`); for a unit it
also holds `unit_base` (`:2402`). Those three fields are what a `base + offset`
rewrite replaces, one at a time.

## The ABI touchpoints, and why this is one change rather than six edits

The block has nowhere to read a runtime base from today, so the fix starts with
one:

- `GuestContext` (`translator.rs:194`): add `pc`, the guest address this block
  was entered at. It is the base every site above adds its offset to.
- `crates/proxy-bridge/src/abi_bridge.rs`: `GUEST_CONTEXT_SIZE` (`:84`), the
  frame arithmetic that depends on it (`:158-166`), the stub's stores and loads
  at `GUEST_REGISTERS * 8 + k` (`:175-200`, `:242`, `:252`), the zeroing list,
  and `create_translated_trampoline{,_with_memory}` (`:107`, `:127`), which need
  the entry address to write into `pc` - `native_bridge` knows the target when it
  asks for the trampoline.
- `crates/translation-core/src/runtime.rs`: `entry` (`:367`), `call` (`:454`),
  `resume` (`:443`) and `run_chain` (`:568`) are where the context is handed to a
  block, so `pc` is set there per entry.
- The prologue: the frame's slots come from `offset_of!(GuestContext, ..)`, so a
  new field shifts them; `STEPS_SLOT` and friends are derived and will follow,
  but the bridge's hardcoded numbers will not.

Stopped after the test and this note. Nothing of the fix is written: half of it
would leave the engine computing addresses from a base nobody set.

## The cache question, answered before the fix rather than after

The persistent cache (`code_cache.rs`) is keyed by the **ELF digest and the
backend identity only** - there is no address in the key, and there never was.
That is precisely why the stale-address defect existed: a translation compiled for
the first load was served to the second load at a different address. So step 4
does not need to remove an address from the key; it makes the cached bytes true at
any address, which is what the key already assumes.

The in-process runtime does keep a map from target address to block
(`runtime.rs:block_for`). That is a lookup, not a key that the code depends on: a
block entered at one address is entered at that address. After this change the
bytes for the same code are identical at every address, so that map could be keyed
by the code instead - an optimisation to consider on its own, not a correctness
requirement of this step.

## Acceptance to add with the fix

```
barzek-run --same-bytes <library.so> <function>
```

translates the function at two windows and prints `identical`, or the first
differing byte with both windows around it. Added with the fix, never before, so
it cannot print something that is not true.
