//! `UDIV`/`SDIV` on both backends, both widths.
//!
//! The expected values are worked out by hand from the architecture's rules - a
//! zero divisor answers zero, and the signed form answers the dividend for the
//! most negative value over -1 - rather than taken from the engine under test,
//! so a reference that is wrong in the same way cannot agree with itself.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// The interpreter's answer: the whole register file, the flags, and the memory.
fn interpreted(code: &[u8], arguments: [u64; 6]) -> ([u64; 31], u8) {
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
    let flags = u8::from(state.flags.n) << 3
        | u8::from(state.flags.z) << 2
        | u8::from(state.flags.c) << 1
        | u8::from(state.flags.v);
    (state.registers, flags)
}

/// The translator's answer for the same body and the same arguments.
fn translated(code: &[u8], arguments: [u64; 6]) -> ([u64; 31], u8) {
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
    (registers, (context.flags & 0xff) as u8)
}

/// Run one case through both backends and require the whole register file to
/// agree, then the expected destination.
fn check(name: &str, words: &[u32], arguments: [u64; 6], expected: u64, destination: usize) {
    let code = bytes(words);
    let (interpreted_registers, interpreted_flags) = interpreted(&code, arguments);
    let (translated_registers, translated_flags) = translated(&code, arguments);
    assert_eq!(
        translated_registers, interpreted_registers,
        "{name}: the whole register file must match the interpreter"
    );
    assert_eq!(
        translated_flags, interpreted_flags,
        "{name}: the flags must match the interpreter"
    );
    assert_eq!(
        translated_registers[destination], expected,
        "{name}: destination X{destination}"
    );
}

// `udiv`/`sdiv x0, x1, x2` and their 32-bit siblings: Rd 0, Rn 1, Rm 2, opcode
// 2 for the unsigned form and 3 for the signed one.
const UDIV: u32 = 0x9ac2_0820;
const SDIV: u32 = 0x9ac2_0c20;
const UDIV32: u32 = 0x1ac2_0820;
const SDIV32: u32 = 0x1ac2_0c20;
const RET: u32 = 0xd65f_03c0;

#[test]
fn udiv_64_bit() {
    check("100 / 7", &[UDIV, RET], [0, 100, 7, 0, 0, 0], 14, 0);
    check("zero divisor", &[UDIV, RET], [0, 100, 0, 0, 0, 0], 0, 0);
    check(
        "all ones over one",
        &[UDIV, RET],
        [0, u64::MAX, 1, 0, 0, 0],
        u64::MAX,
        0,
    );
    check(
        "divisor larger than dividend",
        &[UDIV, RET],
        [0, 3, 5, 0, 0, 0],
        0,
        0,
    );
}

#[test]
fn sdiv_64_bit() {
    check(
        "negative over positive truncates toward zero",
        &[SDIV, RET],
        [0, (-100i64) as u64, 7, 0, 0, 0],
        (-14i64) as u64,
        0,
    );
    check(
        "positive over negative",
        &[SDIV, RET],
        [0, 100, (-7i64) as u64, 0, 0, 0],
        (-14i64) as u64,
        0,
    );
    check(
        "negative over negative",
        &[SDIV, RET],
        [0, (-100i64) as u64, (-7i64) as u64, 0, 0, 0],
        14,
        0,
    );
    check(
        "zero divisor",
        &[SDIV, RET],
        [0, (-100i64) as u64, 0, 0, 0, 0],
        0,
        0,
    );
    // The one quotient that does not fit: the architecture answers the dividend.
    check(
        "most negative over minus one",
        &[SDIV, RET],
        [0, i64::MIN as u64, (-1i64) as u64, 0, 0, 0],
        i64::MIN as u64,
        0,
    );
}

#[test]
fn udiv_32_bit_clears_the_upper_half() {
    // Both operands carry garbage above bit 31: only the low words divide, and
    // the destination's upper half must be zero afterwards.
    check(
        "low words divide",
        &[UDIV32, RET],
        [0, 0xffff_ffff_0000_0064, 0xffff_ffff_0000_0007, 0, 0, 0],
        14,
        0,
    );
    check(
        "zero low word divisor",
        &[UDIV32, RET],
        [0, 0xffff_ffff_0000_0064, 0xffff_ffff_0000_0000, 0, 0, 0],
        0,
        0,
    );
}

#[test]
fn sdiv_32_bit_clears_the_upper_half() {
    // 0xffff_ff9c is -100 in a word; the quotient is -14, and the answer is the
    // zero-extended word 0x0000_0000_ffff_fff2.
    check(
        "negative word over positive word",
        &[SDIV32, RET],
        [0, 0xffff_ffff_ffff_ff9c, 0xffff_ffff_0000_0007, 0, 0, 0],
        0x0000_0000_ffff_fff2,
        0,
    );
    check(
        "most negative word over minus one word",
        &[SDIV32, RET],
        [0, 0xffff_ffff_8000_0000, 0xffff_ffff_ffff_ffff, 0, 0, 0],
        0x0000_0000_8000_0000,
        0,
    );
}

#[test]
fn the_runs_word_decodes_as_an_unsigned_divide() {
    // 0x9ad80841 is the word at alloc_slot+0x470 that the image run refused:
    // sf 1, S clear, opcode 2, Rm 24, Rn 2, Rd 1.
    let instruction = translation_core::arm64::decode(0x9ad8_0841, 0).expect("decodes");
    match instruction {
        translation_core::arm64::Arm64Instruction::Divide {
            rd,
            rn,
            rm,
            signed,
            wide,
        } => {
            assert_eq!((rd, rn, rm), (1, 2, 24), "registers");
            assert!(!signed, "unsigned");
            assert!(wide, "64-bit");
        }
        other => panic!("0x9ad80841 decoded as {other:?}, not a divide"),
    }
    // And the whole body lowers: the word followed by a return.
    let code = bytes(&[0x9ad8_0841, RET]);
    let (interpreted_registers, _) = interpreted(&code, [0, 0, 100, 0, 0, 24]);
    let (translated_registers, _) = translated(&code, [0, 0, 100, 0, 0, 24]);
    assert_eq!(
        translated_registers, interpreted_registers,
        "the run's word"
    );
    // X24 is not one of the six registers the harness passes, so the divisor
    // here is zero and the answer is zero: the decode above is what pins the
    // register fields, and this pins that the body lowers and agrees.
    assert_eq!(translated_registers[1], 0, "a zero divisor answers zero");
}
