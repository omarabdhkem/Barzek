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

/// Build a map holding one body at `address` from `words`.
fn map_of(address: u64, words: &[u32]) -> CodeMap {
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let mut map = CodeMap::new();
    map.insert(address, bytes).expect("one region");
    map
}

fn context(memory: &mut GuestMemory) -> GuestContext {
    GuestContext {
        registers: [0; 31],
        sp: memory.stack_pointer(),
        flags: 0,
        fault: 0,
        steps: translation_core::MAX_EXECUTION_STEPS as u64,
        memory,
    }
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
            let result = runtime.call(entry, &mut context);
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
/// The assertion is on `context.steps`, because exhausting a chain through the
/// dispatcher reaches #188's host stack before the budget, and this test is
/// about the budget.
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
        map.insert(
            0x1000,
            caller_words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        )
        .expect("the caller");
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
        let _ = runtime.call(0x1000, &mut context);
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
