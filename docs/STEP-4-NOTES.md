# Step 4: the translated code reads the library's address at run time

Working note for the branch `step4-runtime-address`. It exists so the next run
picks the work up instead of re-deriving it, and so a reader can tell us a site
is missing before a run is spent on it.

## The tests, and their reds

Two tests in `crates/translation-core/tests/translation_is_address_independent.rs`,
because the engine has two translation paths and a green test only speaks for the
one it takes.

- `the_same_function_emits_the_same_bytes_at_two_addresses` goes through
  `translate`, the single-body path: the fixture's `load_const`
  (`adr x0, #0x560; ldr x0, [x0]; ret`) at `0x1_0000_0000` and `0x1_1000_0000`.
- `a_unit_with_a_call_and_a_falling_off_emits_the_same_bytes_at_two_addresses`
  goes through `translate_unit`, the path the runtime and `code_map_for` take: two
  bodies, the caller `bl`s the second body at `+12` and then runs two instructions
  that are not a terminator, so it falls off the end of its body; the second body
  is `ret`. Translated at the same two addresses.

Red on the branch head, both tests, the assertion reporting every run of differing
bytes rather than only the first:

```
single body: byte 531 of 2423, differing runs ["531..532"]
unit:        byte 531 of 1391, differing runs ["531..532", "616..617", "686..687", "742..743"]
```

The unit path differs at four places, and each one is an absolute address inside a
`mov` immediate:

| offset | bytes at `0x1_0000_0000` | what it is |
| --- | --- | --- |
| 531 | `48 b8 04 00 00 00 01 00 00 00` = `mov rax, 0x1_0000_0004`, stored to `[rsp+0xf0]` | the call's return address, `unit_base + offset + 4` (`:3374-3380`, `:3396-3404`) |
| 616 | `48 b8 00 00 00 00 01 00 00 00` = `mov rax, 0x1_0000_0000` | `store_fault_site(*base)` for the first body (`:936`) |
| 686 | `48 b8 0c 00 00 00 01 00 00 00` = `mov rax, 0x1_0000_000c` | the same fault site for the second body (`base + 12`) |
| 742 | `49 bb 04 00 00 00 01 00 00 00` = `mov r11, 0x1_0000_0004`, then `49 3b c3` `cmp rax, r11` | `emit_unit_return_dispatch` comparing `X30` against the return address (`:5531`) |

The single-body path differs in one place, at the same offset 531, because it has
no unit return-address dispatch and its fault site is `store_fault_site(0)`
(`:338`) - a literal zero that does not move with the address.

**So the single-body test cannot see the unit path**, and the comment at the top of
the test file says so. Two of the four unit sites are unreachable from `translate`
at all, which is how a green single-body test could have shipped over a broken
runtime.

## The sites that bake an address in

Every one of these emits `mov_imm64` with an absolute guest address, so the bytes
change with the address the block was compiled for. Line numbers are at
`36571d3`; the function names are the durable part.

| site | where | what it emits today | what it needs |
| --- | --- | --- | --- |
| `Adr` | `translator.rs:2655-2665` | `guest_address + offset + immediate` | base + `(offset + immediate)` |
| `Adrp` | `translator.rs:2666-2674` | page of `guest_address + offset`, plus immediate | base + page-offset + immediate |
| dispatched call | `translator.rs:2519` in `emit_dispatched_call` | the callee's absolute address into `Outcome.next` | base + `(target - guest_address)` |
| call return address | `translator.rs:3374-3380`, `:3396-3404` | `X30` = `unit_base + offset + 4`, absolute | base + relative offset |
| exception PC | `translator.rs:3190` (trapping `svc`) | `current_pc` | base + offset |
| recorded PC | `translator.rs:5000` in `record_register_slot` | `current_pc` for the SP/register write ring | base + offset |
| unit return-address dispatch | `translator.rs:5531` in `emit_unit_return_dispatch` | `mov r11, imm64` = `base + index*4 + 4`, compared against `X30` | base + offset, or a table of offsets |
| unit fault site | `translator.rs:5578` in `store_fault_site`, called with the body's address at `:936` | `mov rax, imm64` = the body's guest address | base + offset (the single-body path passes `0`, `:338`) |

There is no separate branch-target row. A branch target is a guest address, but it
is only ever used to *find* a label (`patch_unit_fixups`, `:1214-1265`): the bytes
written are a `rel32` displacement to that label, so they do not depend on the
address the unit was compiled for. `FixupTarget::Instruction` is refused on the
unit path, and a `Guest` address that matches no body is an error rather than an
absolute emission. The earlier draft listed that row with no line to point at
because the site it named does not exist.

The encoder holds the address in `guest_address` (`translator.rs:2314`) and the
instruction's own address in `current_pc` (`:2324`, set at `:2630`); for a unit it
also holds `unit_base` (`:2402`). Those three fields are what a `base + offset`
rewrite replaces, one at a time.

## The ABI touchpoints, and why this is one change rather than nine edits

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

Stopped after the tests and this note. Nothing of the fix is written: half of
it would leave the engine computing addresses from a base nobody set.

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
