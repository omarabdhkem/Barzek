//! A field of 31 in the shifted-register add/sub variant is the zero register.
//!
//! ARM Architecture Reference Manual, "ADD (shifted register)" and "SUB
//! (shifted register)": register 31 is ZR in Rn, Rm and Rd, and the stack
//! pointer may not be named in this form at all. The alias "NEG <Xd>, <Xm>" is
//! defined as "SUB <Xd>, XZR, <Xm>", so `neg` is entirely this rule. The SP
//! forms are "ADD (extended register)" and "SUB (extended register)".
//!
//! `neg xd, xm` is `sub xd, xzr, xm`, so the whole of `neg` rides on this rule.
//! It read 31 as the stack pointer, which made every negation `sp - xm`: in the
//! run, memrchr_aligned's backward scan lost its lower bound, walked 156 bytes
//! into the stack, found a newline, and handed LineWriter a write length of
//! -155. The stack pointer is deliberately not zero in these fixtures, so a
//! lowering that reads 31 as SP cannot produce the answers asserted here.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn interpreted(code: &[u8], arguments: [u64; 6]) -> ([u64; 31], u64) {
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = GuestMemory::new().expect("guest memory");
    let state = plan
        .execute_with_state(arguments, &mut memory, MAX_STEPS)
        .expect("the interpreter runs the body");
    (state.registers, state.sp)
}

fn translated(code: &[u8], arguments: [u64; 6]) -> ([u64; 31], u64) {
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
    let mut context = GuestContext::entered_at(GUEST_ADDRESS);
    context.registers = [0u64; 31];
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
    (registers, context.sp)
}

fn check(name: &str, words: &[u32], arguments: [u64; 6]) -> ([u64; 31], u64) {
    let code = bytes(words);
    let (interpreted_registers, interpreted_sp) = interpreted(&code, arguments);
    let (translated_registers, translated_sp) = translated(&code, arguments);
    assert_eq!(
        translated_registers, interpreted_registers,
        "{name}: the whole register file must match the interpreter"
    );
    assert_eq!(
        translated_sp, interpreted_sp,
        "{name}: the stack pointer must match the interpreter"
    );
    (translated_registers, translated_sp)
}

#[test]
fn neg_subtracts_from_zero_and_not_from_the_stack_pointer() {
    // `neg x12, x9` is 0xcb0903ec: sf 1, op SUB, S clear, shifted register,
    // Rm x9, Rn 31, Rd x12. With x9 = 5 the answer is -5.
    // The value goes in with a `movz` inside the block rather than through the
    // entry arguments, which land in x0-x5.
    let (registers, sp) = check(
        "mov x9, #5; neg x12, x9",
        &[0xd280_00a9, 0xcb09_03ec, 0xd65f_03c0],
        [0; 6],
    );
    assert_ne!(sp, 0, "the fixture must not be able to pass on a zero SP");
    assert_eq!(registers[12], 0u64.wrapping_sub(5), "zero minus x9");
    assert_ne!(
        registers[12],
        sp.wrapping_sub(5),
        "the stack pointer minus x9 is the answer this test exists to rule out"
    );
}

#[test]
fn two_negations_in_one_block_agree() {
    // The same rule has to hold for every word in the block, not only the
    // first: the second `neg` reads the same register and must reach the same
    // answer, and the first must not have disturbed the stack pointer.
    let (registers, sp) = check(
        "neg x12, x9; neg x13, x9",
        &[0xd280_00a9, 0xcb09_03ec, 0xcb09_03ed, 0xd65f_03c0],
        [0; 6],
    );
    assert_eq!(registers[12], 0u64.wrapping_sub(5));
    assert_eq!(registers[13], 0u64.wrapping_sub(5));
    assert_ne!(sp, 0, "the fixture must not be able to pass on a zero SP");
}

#[test]
fn the_extended_variant_still_reads_the_stack_pointer() {
    // 0xcb2363e1 is the same shape with bit 21 set: the extended-register
    // variant, where Rn = 31 really is the stack pointer. `sub x1, sp, x3`.
    let (registers, sp) = check(
        "sub x1, sp, x3",
        &[0xd280_0203, 0xcb23_63e1, 0xd65f_03c0],
        [0; 6],
    );
    assert_ne!(sp, 0, "the fixture must not be able to pass on a zero SP");
    assert_eq!(
        registers[1],
        sp.wrapping_sub(0x10),
        "the extended variant reads Rn = 31 as the stack pointer"
    );
}
