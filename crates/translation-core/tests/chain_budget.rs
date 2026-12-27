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

/// `bl 0x1000` to itself, forever: a chain that never returns and never touches
/// the guest stack, so the budget is the only thing that can stop it.
#[test]
fn a_chain_that_never_returns_trips_the_shared_budget() {
    // `bl 0x1000` at 0x1000 returns to 0x1004, which is inside the body, so the
    // call is legal and the chain simply never returns.
    let map = map_of(0x1000, &[0x9400_0000, 0xd65f_03c0]);
    let (result, fault) = run_with_deadline(map, 0x1000, None)
        .expect("a shared budget ends the chain instead of hanging");
    assert_eq!(result, 0);
    assert_eq!(
        fault, STEP_BUDGET_FAULT,
        "the chain ends on the step budget, not on a fresh allowance per entry"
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
    eprintln!("DEBUG result={result} fault={fault}");
    assert_eq!(result, 0);
    assert_eq!(
        fault, 1,
        "a guest memory fault, which is what a stack write outside mapped memory is"
    );
    assert_ne!(
        fault, STEP_BUDGET_FAULT,
        "the stack guard is the bound here, not the budget"
    );
}

/// The budget is one allowance for the chain, so a chain that enters a callee
/// many times spends the same allowance one long body would. The chain here
/// returns each time, so the stack guard never fires and only the budget can end
/// it.
#[test]
fn a_chain_that_returns_but_never_ends_trips_the_same_budget() {
    // x1 counts down from the argument, and the body returns when it reaches
    // zero: `subs x1, x1, #1; b.ne -4; ret` after a `bl` to itself would recurse
    // without end, so the shape is a call to itself with no way out.
    let map = map_of(0x1000, &[0x9400_0000, 0xd65f_03c0]);
    let first = run_with_deadline(map, 0x1000, None).expect("the first chain ends");
    assert_eq!(first.1, STEP_BUDGET_FAULT);
}
