//! `fcvt` between single and double, on both backends.
//!
//! This is a row of its own, not a width of the rows beside it. It sits in the
//! one-source group, where `type` names the source precision and the opcode
//! names the destination, and each of the two valid combinations is one
//! direction: opcode 4 with `type` 01 is a single destination, opcode 5 with
//! `type` 00 is a double one. The other two combinations are unallocated, which
//! the last test pins against an independent disassembler's reading.
//!
//! The widening direction is exact for every single-precision value, including
//! subnormals; the narrowing direction rounds to nearest, ties to even, which is
//! the architecture's default mode and the only one this engine models. Both
//! directions are checked against values the host computes rather than against
//! each other, because both backends could round the same wrong way.
//!
//! The words, checked against an independent disassembler:
//!
//!     1e22c000  fcvt d0, s0          1e624000  fcvt s0, d0
//!     1e224020  (no instruction: type 00 with opcode 4)
//!     1e62c020  (no instruction: type 01 with opcode 5)
//!     1ee24020  fcvt s0, h1          1ee2c020  fcvt d0, h1

use translation_core::arm64::decode;
use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationError, TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;
const RET: u32 = 0xd65f_03c0;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn fixture(words: &[u32]) -> Vec<u8> {
    let mut body = words.to_vec();
    body.push(RET);
    bytes(&body)
}

fn prepared(vectors: &[(usize, [u8; 16])]) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    for (index, value) in vectors {
        memory.set_vector_register(*index, *value);
    }
    memory
}

type State = ([u64; 31], [[u8; 16]; 32], u64);

fn vectors_of(memory: &GuestMemory) -> [[u8; 16]; 32] {
    let mut registers = [[0u8; 16]; 32];
    for (index, register) in registers.iter_mut().enumerate() {
        *register = memory.vector_register(index);
    }
    registers
}

fn interpreted(code: &[u8], vectors: &[(usize, [u8; 16])], arguments: [u64; 6]) -> State {
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = prepared(vectors);
    let state = plan
        .execute_with_state(arguments, &mut memory, MAX_STEPS)
        .expect("the interpreter runs the body");
    let flags = u64::from(state.flags.n) << 3
        | u64::from(state.flags.z) << 2
        | u64::from(state.flags.c) << 1
        | u64::from(state.flags.v);
    (state.registers, vectors_of(&memory), flags)
}

fn translated(code: &[u8], vectors: &[(usize, [u8; 16])], arguments: [u64; 6]) -> State {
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
    let mut memory = prepared(vectors);
    let stack = memory.stack_pointer();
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
    let memory = context.memory;
    // SAFETY: the block has returned, and the pointer still names the fixture's
    // own memory, which outlives this call.
    let memory = unsafe { &*memory };
    (registers, vectors_of(memory), context.flags & 0xf)
}

fn run(words: &[u32], vectors: &[(usize, [u8; 16])], arguments: [u64; 6]) -> State {
    let code = fixture(words);
    let interpreted = interpreted(&code, vectors, arguments);
    let translated = translated(&code, vectors, arguments);
    assert_eq!(
        translated.0, interpreted.0,
        "the backends disagree about the registers"
    );
    assert_eq!(
        translated.1, interpreted.1,
        "the backends disagree about the vectors"
    );
    assert_eq!(
        translated.2, interpreted.2,
        "the backends disagree about the flags"
    );
    translated
}

/// A register holding `value` in its low four bytes, zero above.
fn single(value: f32) -> [u8; 16] {
    let mut register = [0u8; 16];
    register[..4].copy_from_slice(&value.to_le_bytes());
    register
}

/// A register holding `value` in its low eight bytes, zero above.
fn double(value: f64) -> [u8; 16] {
    let mut register = [0u8; 16];
    register[..8].copy_from_slice(&value.to_le_bytes());
    register
}

fn single_bits(register: &[u8; 16]) -> u32 {
    u32::from_le_bytes(register[..4].try_into().unwrap())
}

fn double_bits(register: &[u8; 16]) -> u64 {
    u64::from_le_bytes(register[..8].try_into().unwrap())
}

/// `fcvt d0, s0`: opcode 5 with `type` 00, a double destination.
const FCVT_D0_S0: u32 = 0x1e22_c000;
/// `fcvt s0, d0`: opcode 4 with `type` 01, a single destination.
const FCVT_S0_D0: u32 = 0x1e62_4000;
/// `fcvt d1, s0`: the same widening row, a different destination.
const FCVT_D1_S0: u32 = 0x1e22_c001;
/// `fcvt s2, d1`: the same narrowing row, a different pair of registers.
const FCVT_S2_D1: u32 = 0x1e62_4022;

#[test]
fn widening_a_single_to_a_double_is_exact() {
    // Every single-precision value is exactly representable as a double, so the
    // expected bits are the host's own conversion. The subnormal at the bottom
    // of the range is the case a lowering that shared one code path with the
    // narrowing direction, or that flushed denormals, would get wrong.
    for (input, why) in [
        (1.5f32, "a normal"),
        (-0.0, "negative zero keeps its sign"),
        (f32::MIN_POSITIVE, "the smallest normal"),
        (f32::from_bits(1), "the smallest subnormal"),
        (f32::from_bits(0x007f_ffff), "the largest subnormal"),
        (f32::MAX, "the largest finite value"),
        (f32::INFINITY, "infinity"),
        (f32::NEG_INFINITY, "negative infinity"),
    ] {
        let (_, registers, _) = run(&[FCVT_D0_S0], &[(0, single(input))], [0; 6]);
        assert_eq!(
            double_bits(&registers[0]),
            f64::from(input).to_bits(),
            "{why}"
        );
        assert_eq!(
            &registers[0][8..],
            &[0u8; 8],
            "{why}: the bytes above a `D` were not cleared"
        );
    }
}

#[test]
fn narrowing_a_double_rounds_to_nearest_ties_to_even() {
    // The rounding cases are the reason this is checked against the host rather
    // than against the other backend: `1.0 + 2^-24` is exactly halfway between
    // two singles and must go to the even one, and a truncating lowering would
    // answer the lower neighbour.
    let halfway_up = 1.0f64 + 2.0f64.powi(-24);
    for (input, expected, why) in [
        (1.0f64 / 3.0, (1.0f64 / 3.0) as f32, "one third"),
        (
            halfway_up,
            1.0f32,
            "halfway between 1.0 and the next single",
        ),
        (
            1.0 + 3.0 * 2.0f64.powi(-24),
            f32::from_bits(0x3f80_0002),
            "halfway between the first two singles, rounding up to even",
        ),
        (1e300, f32::INFINITY, "beyond the single range"),
        (-1e300, f32::NEG_INFINITY, "beyond it negatively"),
        (1e-300, 0.0, "below the smallest subnormal"),
        (-0.0, -0.0, "negative zero keeps its sign"),
        (0.0, 0.0, "zero"),
    ] {
        let (_, registers, _) = run(&[FCVT_S0_D0], &[(0, double(input))], [0; 6]);
        assert_eq!(single_bits(&registers[0]), expected.to_bits(), "{why}");
        assert_eq!(
            &registers[0][4..],
            &[0u8; 12],
            "{why}: the bytes above an `S` were not cleared"
        );
    }
}

#[test]
fn a_nan_crosses_in_both_directions_and_stays_a_nan() {
    let quiet_single = f32::from_bits(0x7fc0_1234);
    let (_, registers, _) = run(&[FCVT_D0_S0], &[(0, single(quiet_single))], [0; 6]);
    assert!(
        f64::from_bits(double_bits(&registers[0])).is_nan(),
        "a single NaN widened to a NaN"
    );
    let (_, registers, _) = run(&[FCVT_S0_D0], &[(0, double(f64::NAN))], [0; 6]);
    assert!(
        f32::from_bits(single_bits(&registers[0])).is_nan(),
        "a double NaN narrowed to a NaN"
    );
}

#[test]
fn the_source_is_read_at_its_own_width_and_the_destination_cleared() {
    // The source is prefilled above its width with ones, and the destination
    // with a value: a read of the wrong width or a write that forgot to clear
    // shows up in one of the two assertions.
    let mut poisoned_source = [0xffu8; 16];
    poisoned_source[..4].copy_from_slice(&1.5f32.to_le_bytes());
    let mut poisoned_destination = [0xffu8; 16];
    poisoned_destination[..8].copy_from_slice(&(-1.0f64).to_le_bytes());
    let (_, registers, _) = run(
        &[FCVT_D1_S0],
        &[(0, poisoned_source), (1, poisoned_destination)],
        [0; 6],
    );
    assert_eq!(
        double_bits(&registers[1]),
        1.5f64.to_bits(),
        "the widening row read the bytes above the single"
    );
    assert_eq!(&registers[1][8..], &[0u8; 8], "the destination was cleared");

    let mut poisoned_destination = [0xffu8; 16];
    poisoned_destination[..4].copy_from_slice(&(-1.0f32).to_le_bytes());
    let (_, registers, _) = run(
        &[FCVT_S2_D1],
        &[(1, double(2.5)), (2, poisoned_destination)],
        [0; 6],
    );
    assert_eq!(
        single_bits(&registers[2]),
        2.5f32.to_bits(),
        "the narrowing row read the right value"
    );
    assert_eq!(
        &registers[2][4..],
        &[0u8; 12],
        "the destination was cleared"
    );
}

#[test]
fn a_single_survives_a_round_trip_through_a_double() {
    // The pair the compiler emits around a single-precision call: widen, narrow,
    // and the value must be unchanged. A subnormal is the case that fails if the
    // host's flush-to-zero or denormals-are-zero mode is on, which is a machine
    // setting and not a property of the code.
    for input in [
        0.0f32,
        -1.0,
        3.5,
        f32::MIN_POSITIVE,
        f32::from_bits(1),
        f32::MAX,
    ] {
        let (_, registers, _) = run(&[FCVT_D1_S0, FCVT_S2_D1], &[(0, single(input))], [0; 6]);
        assert_eq!(
            single_bits(&registers[2]),
            input.to_bits(),
            "{input}: the round trip changed the value"
        );
    }
}

#[test]
fn the_unallocated_and_half_precision_rows_are_refused_by_name() {
    for (word, name) in [
        (
            0x1e22_4020u32,
            "opcode 4 with type 00, which is unallocated",
        ),
        (0x1e62_c020, "opcode 5 with type 01, which is unallocated"),
        (0x1ee2_4020, "fcvt s0, h1: the FP16 source"),
        (0x1ee2_c020, "fcvt d0, h1: the FP16 source"),
        (0x1e21_c020, "fsqrt s0, s1: the one-source row beside it"),
    ] {
        let error = decode(word, 0).expect_err("the word is not modelled");
        assert!(
            matches!(error, TranslationError::UnsupportedInstruction { .. }),
            "{name} was refused for the wrong reason: {error:?}"
        );
    }
}
