//! `SWP`, the atomic swap, at every width and every ordering, on both backends.
//!
//! The run reached `__aarch64_swp4_rel` at `0x26cfd0` on 0xb8608020, which is a
//! guest taking a lock. The test asserts both halves of the swap - the register
//! that receives the old memory value and the memory that receives the old
//! register value - because a lowering that loads and forgets to store passes a
//! register-only assertion, and one that stores before loading passes neither.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const DATA_ADDRESS: u64 = 0x8000;
const MAX_STEPS: usize = 1_000_000;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// `SWP <Ws>, <Wt>, [<Xn>]`: `size 111000 A R 1 Rs o3 opc 00 Rn Rt` with `o3`
/// set and `opc` zero.
const fn swp(size_log: u32, acquire: bool, release: bool, rs: u8, rn: u8, rt: u8) -> u32 {
    (size_log << 30)
        | 0x3800_0000
        | ((acquire as u32) << 23)
        | ((release as u32) << 22)
        | (1 << 21)
        | ((rs as u32) << 16)
        | (1 << 15)
        | ((rn as u32) << 5)
        | rt as u32
}

fn memory_with(contents: &[u8]) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(DATA_ADDRESS, contents.to_vec())
        .expect("data region");
    memory
}

fn interpreted(code: &[u8], arguments: [u64; 6], memory: &GuestMemory) -> ([u64; 31], u64) {
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = memory.clone();
    let state = plan
        .execute_with_state(arguments, &mut memory, MAX_STEPS)
        .expect("the interpreter runs the body");
    (
        state.registers,
        memory.read_u64(DATA_ADDRESS).expect("the data word"),
    )
}

fn translated(code: &[u8], arguments: [u64; 6], memory: &GuestMemory) -> ([u64; 31], u64) {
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
    let mut memory = memory.clone();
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
    (
        registers,
        memory.read_u64(DATA_ADDRESS).expect("the data word"),
    )
}

/// One swap, both halves asserted.
fn check(name: &str, word: u32, before: &[u8], register_value: u64, expected_after: &[u8]) {
    let code = bytes(&[word, 0xd65f_03c0]);
    let arguments = [register_value, DATA_ADDRESS, 0xdead_beef_dead_beef, 0, 0, 0];
    let memory = memory_with(before);

    let (interpreted_registers, interpreted_memory) = interpreted(&code, arguments, &memory);
    let (translated_registers, translated_memory) = translated(&code, arguments, &memory);

    assert_eq!(
        translated_registers, interpreted_registers,
        "{name}: the whole register file must match the interpreter"
    );
    assert_eq!(
        translated_memory, interpreted_memory,
        "{name}: the memory image must match the interpreter"
    );
    let expected = u64::from_le_bytes(expected_after.try_into().expect("eight bytes"));
    assert_eq!(translated_memory, expected, "{name}: memory after the swap");
}

#[test]
fn swap_4_bytes_moves_both_halves() {
    let word = swp(2, false, true, 0, 1, 2);
    check(
        "four bytes",
        word,
        &[0x11, 0x22, 0x33, 0x44, 0, 0, 0, 0],
        // A 32-bit swap stores the low word only, so the value's upper half is
        // not part of the store and the register keeps it.
        0x1122_3344_aabb_ccdd,
        &[0xdd, 0xcc, 0xbb, 0xaa, 0, 0, 0, 0],
    );
}

#[test]
fn the_register_receives_the_old_memory_value() {
    let word = swp(2, false, true, 0, 1, 2);
    let code = bytes(&[word, 0xd65f_03c0]);
    let memory = memory_with(&[0x11, 0x22, 0x33, 0x44, 0, 0, 0, 0]);
    let arguments = [0x1122_3344_aabb_ccdd, DATA_ADDRESS, 0, 0, 0, 0];
    let (registers, _) = translated(&code, arguments, &memory);
    assert_eq!(registers[2], 0x4433_2211, "X2 holds the old memory value");
    assert_eq!(registers[0], 0x1122_3344_aabb_ccdd, "X0 is unchanged");
}

#[test]
fn swap_1_2_and_8_bytes() {
    check(
        "one byte",
        swp(0, false, false, 0, 1, 2),
        &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
        0x0000_0000_0000_00aa,
        &[0xaa, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
    );
    check(
        "two bytes",
        swp(1, true, false, 0, 1, 2),
        &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
        0x0000_0000_0000_bbaa,
        &[0xaa, 0xbb, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
    );
    check(
        "eight bytes",
        swp(3, true, true, 0, 1, 2),
        &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
        0x0102_0304_0506_0708,
        &[0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01],
    );
}

#[test]
fn every_ordering_lowers_the_same_way() {
    for (acquire, release) in [(false, false), (true, false), (false, true), (true, true)] {
        let word = swp(2, acquire, release, 0, 1, 2);
        check(
            "ordering variant",
            word,
            &[0x11, 0x22, 0x33, 0x44, 0, 0, 0, 0],
            0x1122_3344_aabb_ccdd,
            &[0xdd, 0xcc, 0xbb, 0xaa, 0, 0, 0, 0],
        );
    }
}

#[test]
fn the_runs_word_decodes_as_a_release_swap_of_four_bytes() {
    let instruction = translation_core::arm64::decode(0xb860_8020, 0).expect("decodes");
    match instruction {
        translation_core::arm64::Arm64Instruction::Swap { rs, rt, rn, width } => {
            assert_eq!((rs, rt, rn), (0, 0, 1), "registers");
            assert_eq!(width, 4, "four bytes");
        }
        other => panic!("0xb8608020 decoded as {other:?}, not a swap"),
    }
}
