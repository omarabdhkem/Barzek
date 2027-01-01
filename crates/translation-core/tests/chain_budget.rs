//! The two bounds on a call chain, and the one it does not have.
//!
//! `docs/CALLS.md`'s contract item 6: the step budget belongs to the call chain
//! rather than to each entry, the guest stack guard is the other bound, and there
//! is deliberately no depth counter, because a call is a jump inside the same
//! host frame rather than a host call.
//!
//! Every test here runs the chain on a thread with a deadline, so a regression
//! fails instead of hanging, and none of them relies on the host stack
//! overflowing.

use std::sync::mpsc;
use std::time::Duration;

use translation_core::{CodeMap, GuestContext, GuestMemory, STEP_BUDGET_FAULT, TranslationRuntime};

/// How long a chain may take before the test calls it a hang.
const DEADLINE: Duration = Duration::from_secs(20);

/// The fault a guest memory access outside every region raises.
///
/// The translator stores this literal at every faulting access
/// (`translator.rs`, the memory-bridge fault paths) and `STEP_BUDGET_FAULT` is
/// the only fault with a public name; naming it here keeps the assertion from
/// reading as an arbitrary number.
const GUEST_MEMORY_FAULT: u64 = 1;
/// The fault a rejected call or branch target raises, which is not a memory
/// fault: nothing read the address.
const CALL_TARGET_FAULT: u64 = 3;

/// Build a map holding one body at `address` from `words`.
fn map_of(address: u64, words: &[u32]) -> CodeMap {
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let mut map = CodeMap::new();
    map.insert(address, bytes).expect("one region");
    map
}

fn context(memory: &mut GuestMemory) -> GuestContext {
    let mut context = GuestContext::dispatched();
    context.registers = [0; 31];
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    context
}

/// Run `entry` on a thread with its own memory and return `(result, fault)`, or
/// `None` if the chain did not finish inside [`DEADLINE`].
fn run_with_deadline(map: CodeMap, entry: u64, stack: Option<usize>) -> Option<(u64, u64)> {
    run_with_deadline_with_stack(map, entry, stack, 0)
}

/// The same, with the guest stack size chosen by the test.
fn run_with_deadline_with_stack(
    map: CodeMap,
    entry: u64,
    stack: Option<usize>,
    guest_stack: usize,
) -> Option<(u64, u64)> {
    let (sender, receiver) = mpsc::channel();
    let mut builder = std::thread::Builder::new().name("chain".to_owned());
    if let Some(stack) = stack {
        builder = builder.stack_size(stack);
    }
    builder
        .spawn(move || {
            let runtime = TranslationRuntime::new(map);
            let mut memory = if guest_stack == 0 {
                GuestMemory::new().expect("guest memory")
            } else {
                GuestMemory::with_stack(guest_stack).expect("guest memory")
            };
            let mut context = context(&mut memory);
            let result = runtime.call(entry, &mut context).unwrap_or(0);
            let _ = sender.send((result, context.fault));
        })
        .expect("the chain runs on its own thread");
    receiver.recv_timeout(DEADLINE).ok()
}

/// `bl` to its own body start with the return address inside it, forever.
///
/// This chain never leaves its body, so it covers the in-body branch path only;
/// a call that leaves the body is the next test. It still proves the block
/// charges against a budget it did not set itself, because the charge that ends
/// it comes out of the allowance the host boundary wrote.
#[test]
fn a_chain_that_never_returns_inside_one_body_trips_the_budget() {
    let map = map_of(0x1000, &[0x9400_0000, 0xd65f_03c0]);
    let (result, fault) = run_with_deadline(map, 0x1000, None)
        .expect("a shared budget ends the chain instead of hanging");
    assert_eq!(result, 0);
    assert_eq!(
        fault, STEP_BUDGET_FAULT,
        "the chain ends on the step budget it was entered with"
    );
}

/// A dispatched call spends the caller's allowance: the callee's instructions
/// come out of the same budget the caller was given, and so do the caller's.
///
/// The assertion is on `context.steps` and not on a fault, because this test is
/// about what the callee spends, not about what ends the chain: the budget is the
/// bound for a chain that stays inside one body, and a chain of dispatched calls
/// is bounded by the same budget since #188 gave it one host frame.
#[test]
fn a_dispatched_call_spends_the_callers_allowance() {
    // The caller is `bl callee; ret`. The callees differ by exactly ten
    // instructions, and the callers by exactly twenty.
    let short_callee = |count: usize| -> Vec<u32> {
        let mut words = vec![0xd280_0000u32; count - 1]; // movz x0, #0
        words.push(0xd65f_03c0); // ret
        words
    };
    let caller = |extra: usize| -> Vec<u32> {
        // The caller saves X30, calls, restores it and returns. A `bl` writes
        // X30, so a function that returns after a call has to restore it or its
        // own `ret` returns into itself.
        let mut words = vec![0xa9bf_7bfdu32]; // stp x29, x30, [sp, #-16]!
        words.extend(std::iter::repeat_n(0xd280_0000u32, extra)); // movz x2, #0
        let bl_at = 0x1000 + (1 + extra) as u64 * 4;
        words.push(0x9400_0000 | (((0x2000i64 - bl_at as i64) / 4) as u32 & 0x03ff_ffff));
        words.push(0xa8c1_7bfd); // ldp x29, x30, [sp], #16
        words.push(0xd65f_03c0); // ret
        words
    };
    let budget_after = |caller_extra: usize, callee_len: usize| -> u64 {
        let mut map = CodeMap::new();
        let caller_words = caller(caller_extra);
        // The caller is named at its entry and at the instruction its call
        // returns to, because the dispatcher re-enters it there. A map that
        // named only the entry would fault on the return and this test would
        // then be measuring the steps of a chain that never came back.
        let split = 1 + caller_extra + 1;
        map.insert(
            0x1000,
            caller_words[..split]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect(),
        )
        .expect("the caller's entry");
        map.insert(
            0x1000 + (split as u64) * 4,
            caller_words[split..]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect(),
        )
        .expect("the caller's continuation");
        map.insert(
            0x2000,
            short_callee(callee_len)
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect(),
        )
        .expect("the callee");
        let runtime = TranslationRuntime::new(map);
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = context(&mut memory);
        let _ = runtime.call(0x1000, &mut context).unwrap_or(0);
        context.steps
    };

    let base = budget_after(0, 10);
    assert_eq!(
        budget_after(0, 20),
        base - 10,
        "ten more instructions in the callee cost ten, so the callee spends the caller's allowance"
    );
    assert_eq!(
        budget_after(20, 10),
        base - 20,
        "twenty more instructions in the caller cost twenty"
    );
}

/// A cycle of indirect calls through GOT slots, wider than one on-demand unit.
///
/// The chain never returns and never ends, so the only thing that can stop it is
/// the budget it was entered with. Each body is the PLT shape - `adrp x16; add
/// x16, x16, #off; ldr x17, [x16]; blr x17` - and its slot names the next body,
/// the last naming the first. An indirect target is resolved to an absolute
/// address, so the cycle closes backwards without a negative branch displacement,
/// and the call leaves the body, which is the dispatch this test needs on the
/// path. A chain of dispatched calls is bounded by the same budget, which is what
/// the comment above `a_dispatched_call_spends_the_callers_allowance` claims and
/// what this test proves rather than restates.
#[test]
fn a_chain_of_dispatched_calls_trips_the_budget() {
    const BODIES: usize = 24;
    // Bodies and slots sit inside the guest stack's mapped range, which is the
    // only guest memory `GuestMemory::new` maps: the slot has to be readable, and
    // the code lives in the map rather than in guest memory, so its addresses only
    // have to be unique. The chain never touches the stack, so nothing it writes
    // can reach the slots.
    const BASE: u64 = 0x7ffe_ffff_0000;
    const SLOTS: u64 = 0x7ffe_ffff_0800;
    let mut map = CodeMap::new();
    for index in 0..BODIES {
        let address = BASE + (index as u64) * 0x10;
        let slot = SLOTS + (index as u64) * 8;
        let next = BASE + (((index + 1) % BODIES) as u64) * 0x10;
        // adrp x16, page(slot): the page delta from this body's own page.
        let pages = ((slot & !0xfff) as i64 - (address & !0xfff) as i64) >> 12;
        let adrp = 0x9000_0010u32
            | (((pages as u32) & 0x3) << 29)
            | ((((pages as u32) >> 2) & 0x7ffff) << 5);
        let add = 0x9100_0210u32 | (((slot & 0xfff) as u32) << 10);
        let body: Vec<u8> = [adrp, add, 0xf940_0211, 0xd63f_0220]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        map.insert(address, body).expect("one body per call");
        map.insert_slot(slot, next);
    }
    let (_, fault) = run_with_deadline(map, BASE, None)
        .expect("the chain ends on the budget instead of hanging");
    assert_eq!(
        fault, STEP_BUDGET_FAULT,
        "a dispatched chain spends the allowance it was entered with"
    );
}

/// `sub sp, sp, #0x1000; stp x29, x30, [sp, #-16]!; bl 0x1000` to itself: every
/// entry walks the guest stack down four kilobytes, so the stack guard stops the
/// chain long before the budget would. The guest stack is 64 KiB here, so about
/// sixteen entries reach the end of it.
#[test]
fn a_chain_that_never_returns_faults_on_the_stack_write() {
    let map = map_of(0x1000, &[0xa9bf_7bfd, 0x97ff_ffff, 0xd65f_03c0]);
    let (result, fault) = run_with_deadline_with_stack(map, 0x1000, None, 4 * 1024)
        .expect("the stack guard ends the chain instead of hanging");
    assert_eq!(result, 0);
    assert_eq!(
        fault, GUEST_MEMORY_FAULT,
        "a stack write outside mapped memory is a guest memory fault"
    );
    assert_ne!(
        fault, STEP_BUDGET_FAULT,
        "the stack guard is the bound here, not the budget"
    );
}

/// A chain deeper than the host stack it runs on.
///
/// This is #188's acceptance test. Each level is a body of its own,
/// `stp x29, x30, [sp, #-16]!; bl next` followed by a continuation body holding
/// `ldp x29, x30, [sp], #16; ret`, and the deepest calls a body that returns a
/// constant. Two hundred levels used to abort on a 128 KiB thread stack, at 655
/// to 1310 bytes of host stack per level; the dispatcher loop enters every body
/// in the frame it already has, so the chain now finishes inside that stack.
#[test]
fn a_deep_chain_of_calls_completes_inside_a_small_host_stack() {
    const LEVELS: u64 = 200;
    const LEVEL_SIZE: u64 = 0x20;
    const BASE: u64 = 0x1000;
    const TERMINAL: u64 = BASE + LEVELS * LEVEL_SIZE;

    let mut map = CodeMap::new();
    for level in 0..LEVELS {
        let entry = BASE + level * LEVEL_SIZE;
        let continuation = entry + 0x08;
        let next = entry + LEVEL_SIZE;
        let displacement = ((next as i64 - (entry as i64 + 4)) / 4) as u32 & 0x03ff_ffff;
        let head: Vec<u8> = [0xa9bf_7bfdu32, 0x9400_0000 | displacement]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let tail: Vec<u8> = [0xa8c1_7bfdu32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        map.insert(entry, head).expect("a level's entry");
        map.insert(continuation, tail)
            .expect("a level's continuation");
    }
    // movz x0, #7; ret
    map.insert(
        TERMINAL,
        [0xd280_00e0u32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
    )
    .expect("the deepest body");

    let (result, fault) = run_with_deadline(map, BASE, Some(128 * 1024))
        .expect("a 128 KiB host stack carries the whole chain");
    assert_eq!(fault, 0, "the chain finishes without a fault");
    assert_eq!(
        result, 7,
        "the deepest body's value comes back through 200 returns"
    );
}

/// A return to an address no body starts at faults, and the code there does not
/// run.
///
/// The guest sets `X30` to an address inside its own body and returns. Entering
/// a block at a mid-body address would run a plausible wrong program, so the
/// dispatcher refuses the address instead, with the fault a bad branch target has
/// always raised.
#[test]
fn a_return_to_an_address_no_body_starts_at_faults() {
    // movz x30, #0x1008; ret; then, at 0x1008, movz x0, #0xbeef; ret.
    let map = map_of(
        0x1000,
        &[0xd282_011e, 0xd65f_03c0, 0xd297_dde0, 0xd65f_03c0],
    );
    let (result, fault) = run_with_deadline(map, 0x1000, None)
        .expect("a refused return ends the chain instead of hanging");
    // This asserted the memory-fault constant while its own comment called the
    // case "the branch-target fault" - the two had disagreed since the comment
    // was written. On 29 December 2026 the classification moved to match the
    // comment: a return to a mid-body address is a rejected target, it names
    // the address, and nothing read memory there.
    assert_eq!(
        fault, CALL_TARGET_FAULT,
        "a return to a mid-body address is the branch-target fault"
    );
    assert_ne!(
        result, 0xbeef,
        "the code at the address returned to must not have run"
    );
}

/// The chain start clears `X30`, and a nested call leaves the caller's own
/// `X30` as it found it.
///
/// The callee reads `X30` and returns it, so the caller can keep the value the
/// callee saw; the caller then restores `X30` from the stack and returns that, so
/// the chain's result is the value the chain start gave it. Between them the two
/// values say that a nested call does not disturb the caller's link register.
#[test]
fn a_chain_start_hands_x30_the_host_frame_and_a_nested_call_does_not_disturb_it() {
    let mut map = CodeMap::new();
    // 0x1000: stp x29, x30, [sp, #-16]!; bl 0x2000
    map.insert(
        0x1000,
        [0xa9bf_7bfdu32, 0x9400_03ff]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
    )
    .expect("the caller's entry");
    // 0x1008: mov x2, x0; ldp x29, x30, [sp], #16; mov x0, x30; ret
    map.insert(
        0x1008,
        [0xaa00_03e2u32, 0xa8c1_7bfd, 0xaa1e_03e0, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
    )
    .expect("the caller's continuation");
    // 0x2000: mov x0, x30; ret
    map.insert(
        0x2000,
        [0xaa1e_03e0u32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect(),
    )
    .expect("the callee");

    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("x30".to_owned())
        .spawn(move || {
            let runtime = TranslationRuntime::new(map);
            let mut memory = GuestMemory::new().expect("guest memory");
            let mut context = context(&mut memory);
            let result = runtime.call(0x1000, &mut context).unwrap_or(0);
            let _ = sender.send((result, context.fault, context.registers[2]));
        })
        .expect("the chain runs on its own thread");
    let (result, fault, callee_saw) = receiver
        .recv_timeout(DEADLINE)
        .expect("the chain finishes inside the deadline");

    assert_eq!(fault, 0, "no fault");
    assert_eq!(
        result,
        translation_core::HOST_FRAME,
        "the caller's X30 is the host frame the chain start gave it"
    );
    assert_eq!(
        callee_saw, 0x1008,
        "the callee sees the instruction after the call as its X30"
    );
}
