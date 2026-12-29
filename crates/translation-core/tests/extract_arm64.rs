//! `EXTR`: the funnel shift across two registers, with the halves the right way
//! round.
//!
//! ARM Architecture Reference Manual, "Extract": `EXTR <Xd>, <Xn>, <Xm>, #lsb`
//! concatenates `Xn:Xm` - **`Xn` is the high half and `Xm` the low half** - and
//! takes the low 64 bits of that concatenation shifted right by `lsb`. So the
//! result is `(Xm >> lsb) | (Xn << (64 - lsb))`, and at 32 bits the funnel is
//! over 32-bit halves: `(Wm >> lsb) | (Wn << (32 - lsb))`.
//!
//! The lowering had the two source registers exchanged, in both widths, and the
//! interpreter had them exchanged the same way - so the differential could not
//! see it, and neither could any fixture shaped like a rotate: `ror` is
//! `extr Xd, Xn, Xn, #lsb`, the same register in both slots, and a swap of one
//! register for itself is invisible. The image printed `hello 27` where qemu
//! printed `hello 55` because of it, inside `Iterator::sum`'s loop.
//!
//! Every fixture here gives the two halves different values, so a swap cannot
//! pass, and one of them is the run's own instruction with the run's own inputs.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// `EXTR <Wd|Xd>, <Wn|Xn>, <Wm|Xm>, #lsb`: `sf 0 0 100111 N 0 Rm imms Rn Rd`.
const fn extr(wide: bool, rd: u32, rn: u32, rm: u32, lsb: u32) -> u32 {
    let sf = wide as u32;
    (sf << 31) | 0x1380_0000 | (sf << 22) | (rm << 16) | (lsb << 10) | (rn << 5) | rd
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

/// Run one `EXTR` with `Xn` in x1 and `Xm` in x2, check the hand value, then
/// check the two backends against each other.
fn check(name: &str, wide: bool, lsb: u32, xn: u64, xm: u64, expected: u64) {
    let word = extr(wide, 0, 1, 2, lsb);
    let code = bytes(&[word, 0xd65f_03c0]);
    let arguments = [0, xn, xm, 0, 0, 0];
    let interpreted = interpreted(&code, arguments);
    let translated = translated(&code, arguments);
    assert_eq!(
        translated[0], expected,
        "{name}: the translated result, from the encoding's definition"
    );
    assert_eq!(
        interpreted[0], expected,
        "{name}: the interpreter's result, from the encoding's definition"
    );
    assert_eq!(
        translated, interpreted,
        "{name}: the whole register file must agree between the backends"
    );
}

#[test]
fn the_runs_instruction_extracts_from_the_second_register() {
    // The image's word at 0x224aa0, `extr x10, x10, x12, #1`, with the inputs
    // the run had: Xn = 0, Xm = 0x38. Xm is the low half, so the answer is
    // 0x38 >> 1 = 0x1c, which is what qemu leaves. The exchange this test was
    // written to catch left 0.
    //
    // The value goes in with a `movz` inside the block: the entry arguments
    // land in x0-x5 and this instruction reads x10 and x12.
    let word = extr(true, 10, 10, 12, 1);
    assert_eq!(word, 0x93cc_054a, "the run's own word");
    let code = bytes(&[0xd280_070c, word, 0xd65f_03c0]); // mov x12, #0x38
    let arguments = [0; 6];
    let interpreted = interpreted(&code, arguments);
    let translated = translated(&code, arguments);
    assert_eq!(translated[10], 0x1c, "Xm >> 1, as qemu answers");
    assert_eq!(interpreted[10], 0x1c, "and the interpreter agrees");
    assert_eq!(translated, interpreted);
}

#[test]
fn the_high_half_is_the_first_source_register() {
    // Both halves non-zero and different, so the two possible readings cannot
    // agree: (0x2222... >> 4) | (0x1111... << 60) = 0x1222222222222222.
    check(
        "extr 64",
        true,
        4,
        0x1111_1111_1111_1111,
        0x2222_2222_2222_2222,
        0x1222_2222_2222_2222,
    );
}

#[test]
fn the_32_bit_funnel_is_over_32_bit_halves() {
    // (0x22222222 >> 4) | (0x11111111 << 28) = 0x12222222, and the destination
    // register's upper half is zero because the 32-bit form writes 32 bits.
    check("extr 32", false, 4, 0x1111_1111, 0x2222_2222, 0x1222_2222);
}

#[test]
fn a_shift_of_zero_answers_the_second_register_whole() {
    // With lsb = 0 the result is Xm itself, which is the cleanest statement of
    // which register is the low half: a swap answers Xn instead.
    check(
        "extr 64 by zero",
        true,
        0,
        0xaaaa_aaaa_aaaa_aaaa,
        0xbbbb_bbbb_bbbb_bbbb,
        0xbbbb_bbbb_bbbb_bbbb,
    );
    check(
        "extr 32 by zero",
        false,
        0,
        0xaaaa_aaaa,
        0xbbbb_bbbb,
        0xbbbb_bbbb,
    );
}

#[test]
fn the_two_halves_meet_without_a_gap_at_the_top() {
    // lsb = 1 puts one bit of Xn at the top and the rest of Xm below it, which
    // is where an off-by-one in the funnel shows up.
    check("extr 64 by one", true, 1, 1, 0, 0x8000_0000_0000_0000);
    check("extr 32 by one", false, 1, 1, 0, 0x8000_0000);
}
