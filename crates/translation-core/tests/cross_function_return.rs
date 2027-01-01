//! The cross-function return rule, as merged in #89.
//!
//! `docs/CALLS.md` rule 5:
//!
//! - `BL` writes `X30`.
//! - `RET` returns to `X30`, from any function, including one in a different
//!   translated body.
//! - `X30 == HOST_FRAME` (`u64::MAX`) is the outermost return: leave to the
//!   host, no fault. A return to zero is a return to an address no body starts
//!   at, and faults.
//! - An unknown return address is a refusal, never a fallthrough, a silent exit
//!   to the host, or a jump to zero.
//!
//! Two bodies, translated together as one unit. The caller is 20 bytes at
//! `0x1000` and its `bl` leaves the body to reach the callee at `0x1100`; the
//! callee is 8 bytes and returns to `0x1008`, the instruction after the call,
//! where the caller adds one to the result and then finishes normally.
//!
//! The two assertions that matter are that the call lowers at all (before this
//! change the branch validator refused any target outside the body) and that
//! the caller's own continuation runs after the callee returns — which is why
//! the caller adds one: a result of 123 would mean the callee ran and the
//! caller never resumed, and 124 means control came back to `0x1008`.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, TranslationBackend,
    TranslationError, TranslationRequest, TranslationUnit, TranslatorBackend, UnitBody,
};

const CALLER_ADDRESS: u64 = 0x1000;
const CALLEE_ADDRESS: u64 = 0x1100;
/// The instruction after `bl` in the caller: where the callee's `ret` lands.
const RETURN_ADDRESS: u64 = 0x1008;

/// The caller: call the callee, then add one to its result and return.
///
/// ```text
/// 0x1000  stp x29, x30, [sp, #-16]!
/// 0x1004  bl  +0xfc              ; -> 0x1100, the callee's body
/// 0x1008  add x0, x0, #1         ; runs only if the return landed here
/// 0x100c  ldp x29, x30, [sp], #16
/// 0x1010  ret                    ; -> X30 as entered, the outermost return
/// ```
const CALLER: &[u32] = &[
    0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
    0x9400_003f, // bl +252 -> 0x1100
    0x9100_0400, // add x0, x0, #1
    0xa8c1_7bfd, // ldp x29, x30, [sp], #16
    0xd65f_03c0, // ret
];

/// The callee: set the result and return to whoever called it.
///
/// ```text
/// 0x1100  movz x0, #123
/// 0x1104  ret                    ; -> X30 == 0x1008, inside the caller
/// ```
const CALLEE: &[u32] = &[
    0xd280_0f60, // movz x0, #123
    0xd65f_03c0, // ret
];

fn instruction_bytes(code: &[u32]) -> Vec<u8> {
    code.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn unit<'a>(caller: &'a [u8], callee: &'a [u8]) -> Vec<UnitBody<'a>> {
    vec![
        UnitBody {
            address: CALLER_ADDRESS,
            code: caller,
        },
        UnitBody {
            address: CALLEE_ADDRESS,
            code: callee,
        },
    ]
}

/// A caller with a call into another body must lower.
#[test]
fn a_caller_with_a_call_into_another_body_lowers() {
    let caller = instruction_bytes(CALLER);
    let callee = instruction_bytes(CALLEE);
    let bodies = unit(&caller, &callee);
    let request = TranslationUnit::new(&bodies, CALLER_ADDRESS);

    let translated = TranslatorBackend::new().translate_unit(&request);
    assert!(
        translated.is_ok(),
        "the translator refused a caller whose `bl` targets a function in another body: {:?}",
        translated.err()
    );

    let planned = InterpreterBackend::new().translate_unit(&request);
    assert!(
        planned.is_ok(),
        "the interpreter refused a caller whose `bl` targets a function in another body: {:?}",
        planned.err()
    );
}

/// The callee's `ret` must land on the instruction after the call in the
/// caller's body, and the caller must then finish normally.
#[test]
fn the_callee_returns_to_the_instruction_after_the_call() {
    let caller = instruction_bytes(CALLER);
    let callee = instruction_bytes(CALLEE);
    let bodies = unit(&caller, &callee);
    let request = TranslationUnit::new(&bodies, CALLER_ADDRESS);

    // The interpreter first: it is the oracle the translator is compared with.
    let planned = InterpreterBackend::new()
        .translate_unit(&request)
        .expect("the interpreter must plan a two-body unit");
    let plan = planned
        .execution_plan()
        .expect("the interpreter returns a plan");
    let mut interpreter_memory = GuestMemory::new().expect("guest memory");
    // Both sides start from the same state, X30 included: a host entry hands
    // the body the host frame, and the reference model has to be given it here
    // because its own entry point zeroes X30.
    let mut entry_state = translation_core::interpreter::GuestState {
        registers: [0u64; 31],
        sp: interpreter_memory.stack_pointer(),
        flags: Default::default(),
    };
    entry_state.registers[30] = translation_core::HOST_FRAME;
    let interpreter_state = plan
        .execute_from_state(&entry_state, &mut interpreter_memory, 1_000_000)
        .expect("the interpreter must run the two-body unit");

    assert_eq!(
        interpreter_state.result, 124,
        "the interpreter must run the callee (123) and then the caller's `add` (+1); \
         a result of 123 would mean the return never reached the caller"
    );

    // Then the translator, with the same arguments and the same guest memory.
    let translated = TranslatorBackend::new()
        .translate_unit(&request)
        .expect("the translator must lower a two-body unit");
    let machine_code = translated.code().expect("translator must emit x86_64");
    let executable =
        ExecutableCode::from_code(machine_code).expect("translated code must be sealable");

    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(CALLER_ADDRESS);
    context.registers = [0u64; 31];
    // A direct entry is a host entry: X30 carries the host frame, which is the
    // address the caller's own `ret` names to end the unit.
    context.registers[30] = translation_core::HOST_FRAME;
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
        // SAFETY: `translate_unit` emits a block with this exact signature.
        std::mem::transmute(executable.as_ptr())
    };
    let result = entry(0, 0, 0, 0, 0, 0, &mut context);

    assert_eq!(
        context.fault, 0,
        "a call and its return must not fault; the block reported fault {}",
        context.fault
    );
    assert_eq!(
        result, 124,
        "the callee's 123 must come back to the caller's `add` at {RETURN_ADDRESS:#x} and leave 124; \
         got {result}"
    );
    assert_eq!(
        context.registers[30],
        translation_core::HOST_FRAME,
        "the block was entered directly, not through a chain root, so the caller's own `ret` \
         hands back the host frame it was entered with; got {:#x}",
        context.registers[30]
    );

    // The final state must match the interpreter, not only the result.
    assert_eq!(
        context.registers, interpreter_state.registers,
        "the translated unit must leave the same register file as the interpreter"
    );
    assert_eq!(
        context.sp, interpreter_state.sp,
        "the translated unit must leave the same stack pointer as the interpreter"
    );
    let interpreter_flags = u64::from(interpreter_state.flags.n) << 3
        | u64::from(interpreter_state.flags.z) << 2
        | u64::from(interpreter_state.flags.c) << 1
        | u64::from(interpreter_state.flags.v);
    assert_eq!(
        context.flags, interpreter_flags,
        "the translated unit must leave the same NZCV as the interpreter"
    );
    assert_eq!(
        memory.regions().collect::<Vec<_>>(),
        interpreter_memory.regions().collect::<Vec<_>>(),
        "the translated unit must leave the same guest memory image as the interpreter"
    );
}

/// A self-call must terminate on its own, never by exhausting the host stack.
///
/// Rule 6 of the contract says the step budget is shared by the whole chain and
/// that the guest stack guard is the other bound: a call is a jump inside one
/// host frame, so a chain that never returns walks `SP` out of mapped memory
/// and faults on the stack write. This test bounds the run externally as well,
/// so a regression fails instead of hanging.
#[test]
fn a_self_call_terminates_through_the_budget_or_the_stack_guard() {
    // `stp x29, x30, [sp, #-16]!` then `bl -4`, which calls the body itself.
    const SELF_CALL: &[u32] = &[
        0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
        0x97ff_ffff, // bl -4 -> 0x1000, the start of this same body
    ];
    let code = instruction_bytes(SELF_CALL);
    let bodies = vec![UnitBody {
        address: CALLER_ADDRESS,
        code: &code,
    }];
    let request = TranslationUnit::new(&bodies, CALLER_ADDRESS);

    let translated = TranslatorBackend::new()
        .translate_unit(&request)
        .expect("a self-call is a legal branch target inside the unit");
    let machine_code = translated.code().expect("translator must emit x86_64");
    let executable =
        ExecutableCode::from_code(machine_code).expect("translated code must be sealable");

    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(CALLER_ADDRESS);
    context.registers = [0u64; 31];
    // A direct entry is a host entry: X30 carries the host frame, which is the
    // address the caller's own `ret` names to end the unit.
    context.registers[30] = translation_core::HOST_FRAME;
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
        // SAFETY: `translate_unit` emits a block with this exact signature.
        std::mem::transmute(executable.as_ptr())
    };
    let result = entry(0, 0, 0, 0, 0, 0, &mut context);

    assert!(
        context.fault == 1 || context.fault == translation_core::STEP_BUDGET_FAULT,
        "an unbounded self-call must stop on the stack write or on the shared budget; \
         the block reported fault {} instead",
        context.fault
    );
    // The block leaves X0 to the host on every path; it is the host boundary,
    // not the block, that turns a fault into u64::MAX.
    let _ = result;

    // The interpreter carries the same contract, and must also terminate.
    let planned = InterpreterBackend::new()
        .translate_unit(&request)
        .expect("the interpreter must plan the self-call");
    let plan = planned
        .execution_plan()
        .expect("the interpreter returns a plan");
    let mut interpreter_memory = GuestMemory::new().expect("guest memory");
    let interpreter_run = plan.execute_with_state([0; 6], &mut interpreter_memory, 200_000);
    assert!(
        interpreter_run.is_err(),
        "the interpreter must refuse to run an unbounded self-call to completion"
    );
}

/// A call as the last instruction of a body returns to the end of that body,
/// where there is no instruction: both backends must refuse it.
///
/// The translator routes that address to the branch-target fault. The
/// interpreter used to record `address_of(next_pc)`, which is the first
/// instruction of the *next* body, so it returned into the callee and ran until
/// the step budget stopped it.
#[test]
fn a_return_to_the_end_of_a_body_is_refused_by_both_backends() {
    // One instruction: a call out of the body.
    const ONLY_A_CALL: &[u32] = &[
        0x9400_0040, // bl +0x100 -> 0x1100
    ];
    let caller = instruction_bytes(ONLY_A_CALL);
    let callee = instruction_bytes(CALLEE);
    let bodies = vec![
        UnitBody {
            address: CALLER_ADDRESS,
            code: &caller,
        },
        UnitBody {
            address: CALLEE_ADDRESS,
            code: &callee,
        },
    ];
    let request = TranslationUnit::new(&bodies, CALLER_ADDRESS);

    let planned = InterpreterBackend::new()
        .translate_unit(&request)
        .expect("the unit is legal to plan");
    let plan = planned
        .execution_plan()
        .expect("the interpreter returns a plan");
    let mut interpreter_memory = GuestMemory::new().expect("guest memory");
    let run = plan.execute_with_state([0; 6], &mut interpreter_memory, 200_000);
    assert!(
        matches!(run, Err(TranslationError::InvalidBranchTarget { .. })),
        "the interpreter must refuse a return to the end of a body, not run past it; got {run:?}"
    );

    let translated = TranslatorBackend::new()
        .translate_unit(&request)
        .expect("the unit is legal to lower");
    let machine_code = translated.code().expect("translator must emit x86_64");
    let executable =
        ExecutableCode::from_code(machine_code).expect("translated code must be sealable");
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(CALLER_ADDRESS);
    context.registers = [0u64; 31];
    // A direct entry is a host entry: X30 carries the host frame, which is the
    // address the caller's own `ret` names to end the unit.
    context.registers[30] = translation_core::HOST_FRAME;
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
        // SAFETY: `translate_unit` emits a block with this exact signature.
        std::mem::transmute(executable.as_ptr())
    };
    let _ = entry(0, 0, 0, 0, 0, 0, &mut context);
    assert_eq!(
        context.fault, 1,
        "a return to the end of a body is the branch-target fault (1), got {}",
        context.fault
    );
}

/// A return to an address inside a body that is not the instruction after a
/// call is refused by both backends, because rule 5 names one kind of return
/// address and this is not it.
#[test]
fn a_return_to_a_mid_body_address_is_refused_by_both_backends() {
    // The callee overwrites X30 with `0x100c`, an instruction inside the caller
    // that no call returns to, and then returns.
    const CALLEE_TO_MID_BODY: &[u32] = &[
        0xd280_0f60, // movz x0, #123
        0xd282_019e, // movz x30, #0x100c
        0xd65f_03c0, // ret
    ];
    let caller = instruction_bytes(CALLER);
    let callee = instruction_bytes(CALLEE_TO_MID_BODY);
    let bodies = vec![
        UnitBody {
            address: CALLER_ADDRESS,
            code: &caller,
        },
        UnitBody {
            address: CALLEE_ADDRESS,
            code: &callee,
        },
    ];
    let request = TranslationUnit::new(&bodies, CALLER_ADDRESS);

    let planned = InterpreterBackend::new()
        .translate_unit(&request)
        .expect("the unit is legal to plan");
    let plan = planned
        .execution_plan()
        .expect("the interpreter returns a plan");
    let mut interpreter_memory = GuestMemory::new().expect("guest memory");
    let run = plan.execute_with_state([0; 6], &mut interpreter_memory, 200_000);
    assert!(
        matches!(run, Err(TranslationError::InvalidBranchTarget { .. })),
        "the interpreter must refuse a return to a mid-body address; got {run:?}"
    );

    let translated = TranslatorBackend::new()
        .translate_unit(&request)
        .expect("the unit is legal to lower");
    let machine_code = translated.code().expect("translator must emit x86_64");
    let executable =
        ExecutableCode::from_code(machine_code).expect("translated code must be sealable");
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(CALLER_ADDRESS);
    context.registers = [0u64; 31];
    // A direct entry is a host entry: X30 carries the host frame, which is the
    // address the caller's own `ret` names to end the unit.
    context.registers[30] = translation_core::HOST_FRAME;
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
        // SAFETY: `translate_unit` emits a block with this exact signature.
        std::mem::transmute(executable.as_ptr())
    };
    let _ = entry(0, 0, 0, 0, 0, 0, &mut context);
    assert_eq!(
        context.fault, 1,
        "a return to a mid-body address is the branch-target fault (1), got {}",
        context.fault
    );
}

/// The unit's bodies may be given in any order: the entry names the one the
/// host enters, and the rest are reachable by address.
#[test]
fn bodies_may_be_given_in_descending_address_order() {
    let caller = instruction_bytes(CALLER);
    let callee = instruction_bytes(CALLEE);
    let bodies = vec![
        UnitBody {
            address: CALLEE_ADDRESS,
            code: &callee,
        },
        UnitBody {
            address: CALLER_ADDRESS,
            code: &caller,
        },
    ];
    let request = TranslationUnit::new(&bodies, CALLER_ADDRESS);

    let planned = InterpreterBackend::new()
        .translate_unit(&request)
        .expect("the interpreter must accept bodies in any order");
    let plan = planned
        .execution_plan()
        .expect("the interpreter returns a plan");
    let mut interpreter_memory = GuestMemory::new().expect("guest memory");
    let state = plan
        .execute_with_state([0; 6], &mut interpreter_memory, 1_000_000)
        .expect("the interpreter must run the unit");
    assert_eq!(
        state.result, 124,
        "the interpreter must reach the caller's `add`"
    );

    let translated = TranslatorBackend::new()
        .translate_unit(&request)
        .expect("the translator must accept bodies in any order");
    let machine_code = translated.code().expect("translator must emit x86_64");
    let executable =
        ExecutableCode::from_code(machine_code).expect("translated code must be sealable");
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(CALLER_ADDRESS);
    context.registers = [0u64; 31];
    // A direct entry is a host entry: X30 carries the host frame, which is the
    // address the caller's own `ret` names to end the unit.
    context.registers[30] = translation_core::HOST_FRAME;
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
        // SAFETY: `translate_unit` emits a block with this exact signature.
        std::mem::transmute(executable.as_ptr())
    };
    let result = entry(0, 0, 0, 0, 0, 0, &mut context);
    assert_eq!(context.fault, 0, "the unit must not fault");
    assert_eq!(result, 124, "the translator must reach the caller's `add`");
}

/// A body that falls off its end faults the same way on both paths.
///
/// The unit path terminated its fault stubs from the start; the single-body path
/// did not, so the invalid-branch stub ran into the step-budget stub and the
/// same defect reported fault 2 through `translate()` and fault 1 through
/// `translate_unit()`. This test pins them together.
#[test]
fn a_body_falling_off_the_end_faults_the_same_on_both_paths() {
    // `movz x0, #1` and nothing else: control runs off the end of the body.
    const FALLS_OFF: &[u32] = &[0xd280_0020];

    let run_single = |code: &[u8]| -> u64 {
        let block = TranslatorBackend::new()
            .translate(&TranslationRequest {
                code,
                guest_address: CALLER_ADDRESS,
            })
            .expect("the body must lower");
        let machine_code = block.code().expect("translator must emit x86_64");
        let executable =
            ExecutableCode::from_code(machine_code).expect("translated code must be sealable");
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = GuestContext::entered_at(CALLER_ADDRESS);
        context.registers = [0u64; 31];
        // A direct entry is a host entry: X30 carries the host frame, which is the
        // address the caller's own `ret` names to end the unit.
        context.registers[30] = translation_core::HOST_FRAME;
        context.sp = memory.stack_pointer();
        context.flags = 0;
        context.thread_pointer = 0;
        context.exception = 0;
        context.exception_pc = 0;
        context.fault_address = 0;
        context.fault_address_valid = 0;
        context.fault = 0;
        context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
        context.memory = &mut memory;
        let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
            // SAFETY: `translate` emits a block with this exact signature.
            std::mem::transmute(executable.as_ptr())
        };
        let _ = entry(0, 0, 0, 0, 0, 0, &mut context);
        context.fault
    };

    let code = instruction_bytes(FALLS_OFF);
    let single = run_single(&code);

    let bodies = vec![UnitBody {
        address: CALLER_ADDRESS,
        code: &code,
    }];
    let request = TranslationUnit::new(&bodies, CALLER_ADDRESS);
    let translated = TranslatorBackend::new()
        .translate_unit(&request)
        .expect("the unit must lower");
    let machine_code = translated.code().expect("translator must emit x86_64");
    let executable =
        ExecutableCode::from_code(machine_code).expect("translated code must be sealable");
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(CALLER_ADDRESS);
    context.registers = [0u64; 31];
    // A direct entry is a host entry: X30 carries the host frame, which is the
    // address the caller's own `ret` names to end the unit.
    context.registers[30] = translation_core::HOST_FRAME;
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
        // SAFETY: `translate_unit` emits a block with this exact signature.
        std::mem::transmute(executable.as_ptr())
    };
    let _ = entry(0, 0, 0, 0, 0, 0, &mut context);
    let unit = context.fault;

    assert_eq!(
        single, unit,
        "the single-body path reported fault {single} and the unit path {unit}; \
         the two paths must not disagree about the same defect"
    );
    assert_eq!(
        single, 1,
        "falling off the end is the branch-target fault (1)"
    );
}
