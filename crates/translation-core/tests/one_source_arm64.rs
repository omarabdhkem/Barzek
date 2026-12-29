//! The data-processing (1 source) group: `RBIT`, `REV16`, `REV32`, `REV`, `CLZ`
//! and `CLS`, at both widths.
//!
//! ARM Architecture Reference Manual, "Data-processing (1 source)": `sf 1 0
//! 11010110 opcode2 opcode Rn Rd`, with `opcode` 000000 RBIT, 000001 REV16,
//! 000010 REV32 at 64 bits and REV at 32, 000011 REV at 64 bits, 000100 CLZ and
//! 000101 CLS. Register 31 is the zero register in both positions and the group
//! does not touch NZCV.
//!
//! Every expected value below is worked out from that definition, by hand, and
//! the inputs are chosen so the answer is readable from the operand: a single
//! set bit for the reversals, the counting boundary for CLZ, and the two ends of
//! the sign run for CLS. The translator and the interpreter are each compared
//! with those values, and then with each other.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;

/// `RBIT`.
const RBIT: u32 = 0b000000;
/// `REV16`.
const REV16: u32 = 0b000001;
/// `REV32` at 64 bits, `REV` at 32.
const REV32_OR_REV: u32 = 0b000010;
/// `REV` at 64 bits.
const REV: u32 = 0b000011;
/// `CLZ`.
const CLZ: u32 = 0b000100;
/// `CLS`.
const CLS: u32 = 0b000101;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// One word of the group: `sf 1 0 11010110 00000 opcode Rn Rd`.
const fn one_source(wide: bool, opcode: u32, rn: u32, rd: u32) -> u32 {
    let sf = wide as u32;
    (sf << 31) | 0x5ac0_0000 | (opcode << 10) | (rn << 5) | rd
}

fn interpreted(code: &[u8], arguments: [u64; 6]) -> [u64; 31] {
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
    state.registers
}

fn translated(code: &[u8], arguments: [u64; 6]) -> [u64; 31] {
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
    registers
}

/// Run `one_source(opcode)` on `value` in both backends and check the hand
/// answer, then check the two backends against each other.
fn check(name: &str, wide: bool, opcode: u32, value: u64, expected: u64) {
    // The operand comes in through x0, which is the first entry argument, and
    // the destination is x1.
    let code = bytes(&[one_source(wide, opcode, 0, 1), 0xd65f_03c0]);
    let arguments = [value, 0, 0, 0, 0, 0];
    let interpreted = interpreted(&code, arguments);
    let translated = translated(&code, arguments);
    assert_eq!(
        translated[1], expected,
        "{name}: the translated result, from the encoding's definition"
    );
    assert_eq!(
        interpreted[1], expected,
        "{name}: the interpreter's result, from the encoding's definition"
    );
    assert_eq!(
        translated, interpreted,
        "{name}: the whole register file must match between the backends"
    );
}

#[test]
fn rbit_reverses_the_order_of_the_bits() {
    // A single set bit at one end lands at the other, which is the whole of the
    // operation and cannot be passed by a byte reversal.
    check(
        "rbit 64 low bit",
        true,
        RBIT,
        0x0000_0000_0000_0001,
        0x8000_0000_0000_0000,
    );
    check(
        "rbit 64 high bit",
        true,
        RBIT,
        0x8000_0000_0000_0000,
        0x0000_0000_0000_0001,
    );
    check("rbit 64 zero", true, RBIT, 0, 0);
    check("rbit 32 low bit", false, RBIT, 0x0000_0001, 0x8000_0000);
    check("rbit 32 high bit", false, RBIT, 0x8000_0000, 0x0000_0001);
    // The word the run stopped on: `rbit w8, w24`.
    assert_eq!(
        one_source(false, RBIT, 24, 8),
        0x5ac0_0308,
        "the run's word must decode from the fields this test builds"
    );
}

#[test]
fn rev16_reverses_the_bytes_within_each_halfword() {
    check(
        "rev16 64",
        true,
        REV16,
        0x0102_0304_0506_0708,
        0x0201_0403_0605_0807,
    );
    check("rev16 32", false, REV16, 0x0102_0304, 0x0201_0403);
}

#[test]
fn rev_reverses_every_byte_in_the_register() {
    check(
        "rev 64",
        true,
        REV,
        0x0102_0304_0506_0708,
        0x0807_0605_0403_0201,
    );
    check("rev 32", false, REV32_OR_REV, 0x0102_0304, 0x0403_0201);
}

#[test]
fn rev32_reverses_the_bytes_within_each_word_and_keeps_the_words_in_place() {
    // The distinction from REV is the position of the words: REV moves them,
    // REV32 does not.
    check(
        "rev32 64",
        true,
        REV32_OR_REV,
        0x0102_0304_0506_0708,
        0x0403_0201_0807_0605,
    );
}

#[test]
fn clz_counts_the_leading_zeros() {
    check("clz 64 lowest bit", true, CLZ, 1, 63);
    check("clz 64 zero", true, CLZ, 0, 64);
    check("clz 64 highest bit", true, CLZ, 0x8000_0000_0000_0000, 0);
    check("clz 32 lowest bit", false, CLZ, 1, 31);
    check("clz 32 zero", false, CLZ, 0, 32);
    check("clz 32 highest bit", false, CLZ, 0x8000_0000, 0);
}

#[test]
fn cls_counts_the_bits_that_match_the_sign_bit() {
    // Zero and all ones are the two ends of the same run: the sign bit is 0 or
    // 1 and every bit after it matches, which is width - 1.
    check("cls 64 zero", true, CLS, 0, 63);
    check("cls 64 all ones", true, CLS, u64::MAX, 63);
    check("cls 32 zero", false, CLS, 0, 31);
    check("cls 32 all ones", false, CLS, 0xffff_ffff, 31);
    // A sign bit that is followed by a different bit has nothing to count.
    check("cls 64 sign only", true, CLS, 0x8000_0000_0000_0000, 0);
    check("cls 32 sign only", false, CLS, 0x8000_0000, 0);
    // The largest positive value differs from its sign bit immediately, so it
    // has no leading sign bits: the count is of bits that match the sign, and
    // the bit after it does not.
    check("cls 64 max positive", true, CLS, 0x7fff_ffff_ffff_ffff, 0);
    check("cls 32 one", false, CLS, 1, 30);
}

#[test]
fn a_register_31_operand_reads_as_zero_and_a_register_31_destination_is_discarded() {
    // `clz x1, xzr` is 64 leading zeros, and `clz xzr, x1` writes nothing: the
    // destination register file is unchanged, which is asserted whole.
    let zero_source = bytes(&[one_source(true, CLZ, 31, 1), 0xd65f_03c0]);
    let arguments = [0xdead_beef_0000_0000, 0, 0, 0, 0, 0];
    assert_eq!(translated(&zero_source, arguments)[1], 64);
    assert_eq!(interpreted(&zero_source, arguments)[1], 64);

    let discard = bytes(&[one_source(true, CLZ, 0, 31), 0xd65f_03c0]);
    let before = [0xdead_beef_0000_0000, 0, 0, 0, 0, 0];
    let translated_registers = translated(&discard, before);
    let interpreted_registers = interpreted(&discard, before);
    assert_eq!(translated_registers, interpreted_registers);
    assert_eq!(
        translated_registers[0], before[0],
        "a destination of 31 discards the result and leaves x0 alone"
    );
}
