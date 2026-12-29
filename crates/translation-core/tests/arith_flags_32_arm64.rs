//! 32-bit `ADDS`/`SUBS` with a real destination, on both backends.
//!
//! This is the form the image run stopped on: `0x6b140074` is
//! `subs w20, w3, w20`, and before this arm it matched neither the 32-bit
//! ADD/SUB arm (which requires `S` clear) nor the 32-bit compare arm (which
//! requires `Rd` 31), so it fell out as unsupported.
//!
//! The values are worked out from the architecture, and the flags are the point:
//! a 32-bit flag result computed on a 64-bit sum carries out of bit 31 into bit
//! 32 and reports a carry the architecture does not, which passes a value check
//! and fails a flag check.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// `ADDS/SUBS <Wd>, <Wn>, <Wm>{, shift #amount}`: sf 0, op, S 1, group 01011.
const fn add_sub32(subtract: bool, rd: u8, rn: u8, rm: u8, shift: u8, amount: u8) -> u32 {
    (if subtract { 1u32 << 30 } else { 0 })
        | (1 << 29)
        | 0x0b00_0000
        | ((shift as u32) << 22)
        | ((rm as u32) << 16)
        | ((amount as u32) << 10)
        | ((rn as u32) << 5)
        | rd as u32
}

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

/// `N` is bit 3, `Z` bit 2, `C` bit 1, `V` bit 0, the order the guest byte packs
/// them.
const fn nzcv(n: bool, z: bool, c: bool, v: bool) -> u8 {
    (n as u8) << 3 | (z as u8) << 2 | (c as u8) << 1 | v as u8
}

fn check(name: &str, word: u32, destination: u64, left: u64, right: u64, value: u64, flags: u8) {
    let code = bytes(&[word, 0xd65f_03c0]);
    let arguments = [destination, left, right, 0, 0, 0];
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
    assert_eq!(translated_registers[0], value, "{name}: X0 after the op");
    assert_eq!(translated_flags, flags, "{name}: NZCV");
}

#[test]
fn subs_32_writes_a_register_and_truncates_the_flags() {
    let word = add_sub32(true, 0, 1, 2, 0, 0);

    // 1 - 2 borrows: C is 0 after a subtract that borrows, and the result is
    // zero-extended, so the destination's dirty upper half is gone.
    check(
        "one minus two borrows",
        word,
        0xffff_ffff_ffff_ffff,
        0xffff_ffff_0000_0001,
        0xffff_ffff_0000_0002,
        0x0000_0000_ffff_ffff,
        nzcv(true, false, false, false),
    );

    // 0xffffffff - 1 does not borrow: C is 1, and the sum's carry out of bit 31
    // must not be read as a 64-bit carry.
    check(
        "all ones minus one carries",
        word,
        0,
        0xffff_ffff_ffff_ffff,
        0xffff_ffff_0000_0001,
        0x0000_0000_ffff_fffe,
        nzcv(true, false, true, false),
    );

    // 0x7fffffff - 0xffffffff is the signed overflow: the true result is
    // 0x80000000, so N and V are both set and C is 0.
    check(
        "signed overflow",
        word,
        0,
        0x0000_0000_7fff_ffff,
        0x0000_0000_ffff_ffff,
        0x0000_0000_8000_0000,
        nzcv(true, false, false, true),
    );

    // Equal operands: the result is zero, so Z and C are set.
    check(
        "equal operands",
        word,
        0xffff_ffff_0000_0000,
        0x0000_0000_1234_5678,
        0x0000_0000_1234_5678,
        0,
        nzcv(false, true, true, false),
    );
}

#[test]
fn adds_32_writes_a_register_and_truncates_the_flags() {
    let word = add_sub32(false, 0, 1, 2, 0, 0);

    // 0xffffffff + 1 carries out of bit 31: C is 1 and Z is 1, where a 64-bit
    // sum would report C clear.
    check(
        "all ones plus one",
        word,
        0xffff_ffff_ffff_ffff,
        0x0000_0000_ffff_ffff,
        0x0000_0000_0000_0001,
        0,
        nzcv(false, true, true, false),
    );

    // 0x7fffffff + 1 is the signed overflow.
    check(
        "signed overflow",
        word,
        0,
        0x0000_0000_7fff_ffff,
        0x0000_0000_0000_0001,
        0x0000_0000_8000_0000,
        nzcv(true, false, false, true),
    );
}

#[test]
fn a_shifted_operand_is_taken_at_32_bits() {
    // `subs w0, w1, w2, lsl #1`: the shift is inside the word, so 0x80000000
    // shifted left by one is zero rather than a carry into bit 32, and the
    // subtraction is 0xffffffff - 0.
    let word = add_sub32(true, 0, 1, 2, 0b00, 1);
    check(
        "shifted operand",
        word,
        0,
        0x0000_0000_ffff_ffff,
        0x0000_0000_8000_0000,
        0x0000_0000_ffff_ffff,
        nzcv(true, false, true, false),
    );
}
