//! `BLR`/`BR`: a call or a jump whose target is in a register.
//!
//! Until now both were refused by the translator and executed by the
//! interpreter, which is the one shape this engine treats as a defect: a body
//! that runs on one backend and not the other. `docs/CALLS.md` step 3 is where
//! the indirect remainder lives, and the corpus census counts `BR`/`BLR` as a
//! blocker on 356 functions of libc alone.
//!
//! The block hands the register's value to the chain's dispatcher and returns,
//! which is the path a direct call that leaves the body already takes, so the
//! callee is entered the same way and its `ret` returns the same way. `BLR`
//! writes X30 first; `BR` does not.
//!
//! The expected answer is 42, which is the callee's own `mov x0, #42`, and qemu
//! was run on the same six words in a freestanding aarch64 program to confirm it
//! rather than to assume it: `str x30, [sp, #-16]!` `blr x0` `ldr x30, [sp], #16`
//! `ret` as the caller, `mov x0, #42` `ret` as the callee, entered with `x0`
//! holding the callee's address, and qemu answered 42.
//!
//! The caller saves X30 because `BLR` overwrites it - a caller that did not
//! would return to itself, which is what the first version of this test did and
//! why it ran the step budget out.

use translation_core::{
    CodeMap, EngineError, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const CALLER: u64 = 0x1000;
const CALLEE: u64 = 0x2000;

/// The caller as a real function has to be written: `BLR` overwrites X30, so a
/// function that wants to return saves it first.
///
/// `str x30, [sp, #-16]!` / `blr x0` / `ldr x30, [sp], #16` / `ret`.
const BLR_CALLER: [u32; 4] = [0xf81f_0ffe, 0xd63f_0000, 0xf841_07fe, 0xd65f_03c0];
/// `br x0`.
const BR_CALLER: [u32; 1] = [0xd61f_0000];
/// `mov x0, #42; ret`.
const CALLEE_WORDS: [u32; 2] = [0xd280_0540, 0xd65f_03c0];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn map(caller: &[u32]) -> CodeMap {
    let mut map = CodeMap::new();
    // The map splits at call sites: the return address of the call is a body
    // start, so the caller is four one-instruction bodies rather than one.
    for (index, word) in caller.iter().enumerate() {
        map.insert(CALLER + (index as u64) * 4, word.to_le_bytes().to_vec())
            .expect("the caller maps");
    }
    map.insert(CALLEE, bytes(&CALLEE_WORDS))
        .expect("the callee maps");
    map
}

fn run_translated(caller: &[u32]) -> Result<u64, EngineError> {
    let runtime = TranslationRuntime::new(map(caller));
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(CALLER);
    context.registers = [0; 31];
    context.registers[0] = CALLEE;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    runtime.call(CALLER, &mut context)?;
    Ok(context.registers[0])
}

fn run_interpreted(caller: &[u32]) -> u64 {
    let mut memory = GuestMemory::new().expect("guest memory");
    let caller_bytes = bytes(caller);
    let callee_bytes = bytes(&CALLEE_WORDS);
    let bodies: Vec<(u64, &[u8])> = vec![(CALLER, &caller_bytes), (CALLEE, &callee_bytes)];
    let plan = ReferenceInterpreter::compile_unit(&bodies, CALLER).expect("the unit compiles");
    plan.execute_with_state([CALLEE, 0, 0, 0, 0, 0], &mut memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the unit")
        .registers[0]
}

#[test]
fn a_call_through_a_register_reaches_the_callee_and_returns_its_value() {
    assert_eq!(
        run_translated(&BLR_CALLER).expect("the translated call runs"),
        42,
        "translator: BLR reaches the callee and the callee's value comes back"
    );
    assert_eq!(
        run_interpreted(&BLR_CALLER),
        42,
        "interpreter: the same call answers the same value"
    );
}

#[test]
fn a_jump_through_a_register_reaches_the_callee_without_a_return_address() {
    assert_eq!(
        run_translated(&BR_CALLER).expect("the translated jump runs"),
        42,
        "translator: BR reaches the callee"
    );
    assert_eq!(
        run_interpreted(&BR_CALLER),
        42,
        "interpreter: the same jump answers the same value"
    );
}

#[test]
fn a_register_holding_an_address_with_no_body_is_refused_by_name() {
    // The target is read at run time, so the refusal has to happen there: an
    // address the map does not hold must not become a jump into nothing.
    let runtime = TranslationRuntime::new(map(&BLR_CALLER));
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(CALLER);
    context.registers = [0; 31];
    context.registers[0] = 0x9000;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let error = runtime
        .call(CALLER, &mut context)
        .expect_err("an address with no body is refused");
    let text = error.to_string();
    assert!(
        text.contains("0x9000"),
        "the refusal names the address the register held: {text}"
    );
}
