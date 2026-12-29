//! A field of 31, resolved by the form rather than by the field.
//!
//! ARM Architecture Reference Manual, the register-31 rule: in most forms 31
//! names the zero register, and in a few it names the stack pointer. Which one
//! it is belongs to the encoding, not to the field, so each arm has to decide.
//! The decoder used to refuse 31 outright in a dozen places, which is the same
//! mistake from the other side: `orr x24, x9, xzr, lsl #8` (0xaa1f2138) was the
//! run's refusal at code offset 32, and `udiv x1, xzr, x2` could not decode at
//! all.
//!
//! Every fixture keeps the stack pointer away from zero, because a stack
//! pointer of zero makes a zero-register read and a stack-pointer read agree
//! and the test cannot fail. The two forms are asserted on the same field of
//! 31, in both directions: a form where 31 is ZR must ignore the stack pointer,
//! and a form where 31 is SP must read it.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// The whole architectural result: registers, NZCV, and the stack pointer.
type Result31 = ([u64; 31], u8, u64);

fn interpreted(code: &[u8], arguments: [u64; 6], stack: u64) -> Result31 {
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .set_stack_pointer(stack)
        .expect("the fixture's stack pointer is usable");
    let state = plan
        .execute_with_state(arguments, &mut memory, MAX_STEPS)
        .expect("the interpreter runs the body");
    let flags = u8::from(state.flags.n) << 3
        | u8::from(state.flags.z) << 2
        | u8::from(state.flags.c) << 1
        | u8::from(state.flags.v);
    (state.registers, flags, state.sp)
}

fn translated(code: &[u8], arguments: [u64; 6], stack: u64) -> Result31 {
    let backend = TranslatorBackend::new();
    let block = backend
        .translate_with_options(
            &TranslationRequest {
                code,
                guest_address: GUEST_ADDRESS,
            },
            Options::default(),
        )
        .expect("the translator accepts the body");
    let machine_code = block.code().expect("the translator emitted code");
    let executable = ExecutableCode::from_code(machine_code).expect("seal the code");
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .set_stack_pointer(stack)
        .expect("the fixture's stack pointer is usable");
    let mut context = GuestContext::entered_at(GUEST_ADDRESS);
    context.registers = [0u64; 31];
    context.sp = stack;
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
        // SAFETY: the emitted block follows this signature and keeps every guest
        // value inside its own frame.
        std::mem::transmute(executable.as_ptr())
    };
    let result = entry(
        arguments[0],
        arguments[1],
        arguments[2],
        arguments[3],
        arguments[4],
        arguments[5],
        &mut context,
    );
    assert_eq!(context.fault, 0, "the block reported a fault");
    let mut registers = context.registers;
    registers[0] = result;
    (registers, (context.flags & 0xff) as u8, context.sp)
}

/// Run one word in both backends from the same state and hand back both
/// answers, so each test can assert the architecture's value and then that the
/// backends agree.
fn run(words: &[u32], arguments: [u64; 6], stack: u64) -> (Result31, Result31) {
    let mut body = words.to_vec();
    body.push(0xd65f_03c0); // ret
    let code = bytes(&body);
    (
        translated(&code, arguments, stack),
        interpreted(&code, arguments, stack),
    )
}

/// A stack pointer that is not zero and is inside a mapped region, so a
/// zero-register read and a stack-pointer read can never produce the same value
/// here and the fixture is still one the sandbox accepts.
fn stack() -> u64 {
    let memory = GuestMemory::new().expect("guest memory");
    let stack = memory.stack_pointer();
    assert_ne!(
        stack, 0,
        "the fixture must not run with a zero stack pointer"
    );
    stack
}

/// `N` bit 3, `Z` bit 2, `C` bit 1, `V` bit 0.
const fn nzcv(n: bool, z: bool, c: bool, v: bool) -> u8 {
    (n as u8) << 3 | (z as u8) << 2 | (c as u8) << 1 | v as u8
}

#[test]
fn the_runs_refusal_is_a_shifted_orr_on_the_zero_register() {
    // 0xaa1f2138: sf 1, opc 01 (ORR), 01010, shift 00, N 0, Rm 31, imm6 8,
    // Rn 9, Rd 24 - `orr x24, x9, xzr, lsl #8`. The manual's operand order is
    // "ORR <Xd>, <Xn>, <Xm>{, <shift> #amount}", so the shift applies to Rm,
    // which is the zero register here: the result is x9 unchanged. Rm = 31 with
    // a nonzero shift is a legal encoding, which is why the decoder refusing it
    // was the bug, but it contributes nothing.
    // `mov x9, #0x1234` first: the entry arguments land in x0-x5, and this
    // instruction reads x9.
    let (translated, interpreted) = run(&[0xd282_4689, 0xaa1f_2138], [0; 6], stack());
    assert_eq!(
        translated.0[24], 0x1234,
        "x9 OR (xzr shifted by 8), which is x9"
    );
    assert_eq!(interpreted.0[24], 0x1234);
    assert_eq!(translated.1, interpreted.1, "ORR does not touch NZCV");
    assert_eq!(translated, interpreted, "the whole state must agree");
    assert_eq!(translated.2, stack(), "the stack pointer is untouched");
}

#[test]
fn a_divide_whose_dividend_field_is_31_divides_zero() {
    // `udiv x1, xzr, x2`: 0x9ac20be1. Zero divided by four is zero, and if the
    // 31 were read as the stack pointer the quotient would be the stack
    // pointer's own value over four, which is why the fixture's SP is not zero.
    let (translated, interpreted) = run(&[0x9ac2_0be1], [0, 0, 4, 0, 0, 0], stack());
    assert_eq!(translated.0[1], 0, "zero divided by four");
    assert_eq!(interpreted.0[1], 0);
    assert_eq!(translated.2, stack(), "the stack pointer is untouched");
    assert_eq!(translated, interpreted);
}

#[test]
fn a_multiply_whose_operand_field_is_31_multiplies_zero() {
    // `mul x1, xzr, x2` is `madd x1, xzr, x2, xzr`: 0x9b027fe1. Both the
    // multiplicand and the addend are the zero register.
    let (translated, interpreted) = run(&[0x9b02_7fe1], [0, 0, 0xffff, 0, 0, 0], stack());
    assert_eq!(translated.0[1], 0, "zero times anything is zero");
    assert_eq!(interpreted.0[1], 0);
    assert_eq!(translated, interpreted);
}

#[test]
fn a_variable_shift_by_a_zero_register_count_shifts_by_zero() {
    // `lslv x1, x2, xzr` is 0x9adf2041: the shift count is the low bits of the
    // zero register, so the value passes through unchanged.
    let (translated, interpreted) = run(&[0x9adf_2041], [0, 0, 0x1234, 0, 0, 0], stack());
    assert_eq!(translated.0[1], 0x1234, "shifted by zero");
    assert_eq!(interpreted.0[1], 0x1234);
    assert_eq!(translated, interpreted);
}

#[test]
fn a_movk_into_the_zero_register_writes_nothing() {
    // `movk xzr, #1` is 0xf280003f. The destination is discarded, and in
    // particular the stack pointer must not be written: the frame keeps 31's
    // slot for it, so a lowering that stored there would move the stack.
    let (translated, interpreted) = run(&[0xf280_003f], [0; 6], stack());
    assert_eq!(translated.2, stack(), "the stack pointer must not move");
    assert_eq!(interpreted.2, stack());
    assert_eq!(translated, interpreted);
}

#[test]
fn the_same_field_of_31_is_read_as_the_stack_pointer_where_the_form_says_so() {
    // `cmp sp, #0` is `subs xzr, sp, #0`, 0xf10003ff. With a non-zero stack
    // pointer the result is not zero, so Z is clear and C is set because the
    // subtraction does not borrow. Reading the field as the zero register would
    // set Z instead, which is the whole difference this test exists to catch.
    let (translated, interpreted) = run(&[0xf100_03ff], [0; 6], stack());
    assert_eq!(
        translated.1,
        nzcv(false, false, true, false),
        "SP minus zero: no borrow, not zero, not negative"
    );
    assert_eq!(interpreted.1, translated.1);
    assert_eq!(translated, interpreted);
    assert_eq!(
        translated.2,
        stack(),
        "a compare does not move the stack pointer"
    );
}
