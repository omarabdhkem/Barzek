//! The single-precision rows of the four scalar families busybox refuses.
//!
//! `fcsel`, `fmul`, `fadd`, `fdiv`, `fsub`, `fneg` and the `fmov` immediate were
//! lowered at double precision first, because that is the half the image's
//! double-precision code refuses on. The single-precision rows share their
//! layouts and differ only in `type`, which is exactly the difference a lowering
//! can ignore and still run: the operation is the same, the register file is the
//! same, and nothing faults. So every test here asserts the value the
//! architecture defines rather than only that the two backends agree, and the
//! sources are prefilled above their width with a pattern that no correct answer
//! can contain. A backend that read eight bytes of an `S` register would compute
//! a NaN from those bytes and disagree with the expected value here; the
//! differential alone would not see it, because the interpreter could make the
//! same mistake.
//!
//! Every word below was built from the encoding's fields and checked against an
//! independent disassembler before it was written down:
//!
//!     1e220820  fmul s0, s1, s2      1e221820  fdiv s0, s1, s2
//!     1e222820  fadd s0, s1, s2      1e223820  fsub s0, s1, s2
//!     1e220c20  fcsel s0, s1, s2, eq 1e221c20  fcsel s0, s1, s2, ne
//!     1e20c020  fabs s0, s1          1e214020  fneg s0, s1
//!     1e2e1000  fmov s0, #1.0        1e201000  fmov s0, #2.0
//!     1e3e1000  fmov s0, #-1.0       1e2c1000  fmov s0, #0.5
//!     1e3c1000  fmov s0, #-0.5       1e2f9000  fmov s0, #1.75
//!
//! and the neighbours that are still not modelled, each refused by name in the
//! last test:
//!
//!     1e21c020  fsqrt s0, s1         1e244020  frintn s0, s1
//!     1e224820  fmax s0, s1, s2      1e228820  fnmul s0, s1, s2
//!     1e212000  fcmp s0, s1          1ee20820  fmul h0, h1, h2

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

/// The whole architectural result a fixture can see: the GPRs and all
/// thirty-two vector registers, so the two backends are compared field by field
/// and not only where the test looks.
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

/// A register holding `value` in its low four bytes and a byte pattern above it
/// that no single-precision value can contain.
///
/// This is the width probe. A lowering that read eight bytes and treated them as
/// a double would read `0xff` into the exponent and the mantissa and compute a
/// NaN, so the expected value below fails; a lowering that read four bytes is
/// unaffected by what sits above them.
fn single_over_poison(value: f32) -> [u8; 16] {
    let mut register = [0xffu8; 16];
    register[..4].copy_from_slice(&value.to_le_bytes());
    register
}

fn bits_of(register: &[u8; 16]) -> u32 {
    u32::from_le_bytes(register[..4].try_into().unwrap())
}

fn value_of(register: &[u8; 16]) -> f32 {
    f32::from_le_bytes(register[..4].try_into().unwrap())
}

fn assert_zero_above_the_value(register: &[u8; 16], what: &str) {
    assert_eq!(
        &register[4..],
        &[0u8; 12],
        "{what}: the bytes above the value's width were not cleared"
    );
}

/// `fmul s0, s1, s2`: two-source group, opcode 0000, `type` 00.
const FMUL_S0_S1_S2: u32 = 0x1e22_0820;
/// `fdiv s0, s1, s2`: opcode 0001.
const FDIV_S0_S1_S2: u32 = 0x1e22_1820;
/// `fadd s0, s1, s2`: opcode 0010.
const FADD_S0_S1_S2: u32 = 0x1e22_2820;
/// `fsub s0, s1, s2`: opcode 0011.
const FSUB_S0_S1_S2: u32 = 0x1e22_3820;
/// `cmp x0, x1`: sets the guest's flags from an integer comparison, which is
/// how the select tests below get a condition without depending on `fcmp`.
const CMP_X0_X1: u32 = 0xeb01_001f;
/// `fcsel s0, s1, s2, eq`.
const FCSEL_S0_S1_S2_EQ: u32 = 0x1e22_0c20;
/// `fcsel s0, s1, s2, ne`.
const FCSEL_S0_S1_S2_NE: u32 = 0x1e22_1c20;
/// `fneg s0, s1`: one-source group, opcode 000010, `type` 00.
const FNEG_S0_S1: u32 = 0x1e21_4020;
/// `fabs s0, s1`: opcode 000001, `type` 00.
const FABS_S0_S1: u32 = 0x1e20_c020;

#[test]
fn the_four_arithmetic_rows_compute_at_single_width() {
    // The expected values are the host's own `f32` arithmetic: IEEE single
    // precision with round-to-nearest-even is what the architecture defines, and
    // the point of the test is that the row is computed at that width at all.
    // `0.1 + 0.2` and `1.0 / 3.0` are the two where a double computation
    // narrowed at the end would differ in the last bit on some inputs, and the
    // exact bit patterns are asserted for that reason.
    for (word, left, right, expected, why) in [
        (FMUL_S0_S1_S2, 1.5f32, 2.5f32, 3.75f32, "an exact product"),
        (FDIV_S0_S1_S2, 1.0, 3.0, 1.0 / 3.0, "one third"),
        (FADD_S0_S1_S2, 0.1, 0.2, 0.1 + 0.2, "a sum that rounds"),
        (FSUB_S0_S1_S2, 3.0, 0.5, 2.5, "an exact difference"),
        (
            FMUL_S0_S1_S2,
            3.0e38,
            10.0,
            f32::INFINITY,
            "overflow to infinity",
        ),
        (FDIV_S0_S1_S2, 1.0, 0.0, f32::INFINITY, "division by zero"),
        (
            FADD_S0_S1_S2,
            f32::from_bits(1),
            f32::from_bits(1),
            f32::from_bits(2),
            "two subnormals add exactly",
        ),
    ] {
        let vectors = [(1, single(left)), (2, single(right))];
        let (_, registers, _) = run(&[word], &vectors, [0; 6]);
        assert_eq!(value_of(&registers[0]), expected, "{why}");
        assert_eq!(
            bits_of(&registers[0]),
            expected.to_bits(),
            "{why}: the bits"
        );
        assert_zero_above_the_value(&registers[0], why);
    }
}

#[test]
fn the_arithmetic_rows_do_not_read_the_bytes_above_the_value() {
    // The same operations over sources whose bytes 4..16 are all ones. Reading
    // eight bytes as a double would produce a NaN; reading four produces the
    // same value the test above asserts. This is the check the differential
    // cannot make, because the interpreter could read the same eight bytes.
    for (word, left, right, expected) in [
        (FMUL_S0_S1_S2, 1.5f32, 2.5f32, 3.75f32),
        (FDIV_S0_S1_S2, 1.0, 4.0, 0.25),
        (FADD_S0_S1_S2, 0.5, 0.25, 0.75),
        (FSUB_S0_S1_S2, 7.0, 0.5, 6.5),
    ] {
        let vectors = [
            (1, single_over_poison(left)),
            (2, single_over_poison(right)),
            (0, single_over_poison(-99.0)),
        ];
        let (_, registers, _) = run(&[word], &vectors, [0; 6]);
        assert_eq!(
            bits_of(&registers[0]),
            expected.to_bits(),
            "0x{word:08x}: the operation read the bytes above the value"
        );
        assert_zero_above_the_value(&registers[0], "the destination");
    }
}

#[test]
fn fcsel_selects_four_bytes_on_the_flags() {
    // The sources differ above their width, so a select that moved eight bytes
    // would carry `0xff` into the result's upper half, and one that selected on
    // a reconstructed number would not carry a NaN payload through.
    let nan_bits = 0x7fc0_1234u32;
    let mut nan = [0u8; 16];
    nan[..4].copy_from_slice(&nan_bits.to_le_bytes());
    for (word, arguments, expected, why) in [
        (
            FCSEL_S0_S1_S2_EQ,
            [2u64, 2, 0, 0, 0, 0],
            nan_bits,
            "equal: s1",
        ),
        (
            FCSEL_S0_S1_S2_EQ,
            [2, 3, 0, 0, 0, 0],
            0x3fc0_0000,
            "not equal: s2",
        ),
        (
            FCSEL_S0_S1_S2_NE,
            [2, 3, 0, 0, 0, 0],
            nan_bits,
            "not equal: s1",
        ),
        (
            FCSEL_S0_S1_S2_NE,
            [2, 2, 0, 0, 0, 0],
            0x3fc0_0000,
            "equal: s2",
        ),
    ] {
        let vectors = [(1, nan), (2, single_over_poison(1.5)), (0, single(9.0))];
        let (_, registers, _) = run(&[CMP_X0_X1, word], &vectors, arguments);
        assert_eq!(bits_of(&registers[0]), expected, "{why}");
        assert_zero_above_the_value(&registers[0], why);
    }
}

#[test]
fn fneg_and_fabs_flip_the_sign_bit_of_a_single() {
    // `fneg` on `0x80000001` is the case that separates the two widths: the
    // value's sign bit is bit 31, and a lowering that flipped bit 63 would leave
    // the low word unchanged and still pass a test that only looked at a NaN.
    for (word, input, expected, why) in [
        (FNEG_S0_S1, 1.0f32, (-1.0f32).to_bits(), "negate a normal"),
        (
            FNEG_S0_S1,
            0.0,
            (-0.0f32).to_bits(),
            "negate zero keeps the sign",
        ),
        (
            FNEG_S0_S1,
            f32::from_bits(0x8000_0001),
            0x0000_0001,
            "the sign bit is bit 31, not bit 63",
        ),
        (
            FABS_S0_S1,
            -7.5,
            7.5f32.to_bits(),
            "clear the sign and keep the value",
        ),
        (
            FABS_S0_S1,
            f32::from_bits(0xffc0_1234),
            0x7fc0_1234,
            "clear the sign and keep a NaN payload",
        ),
    ] {
        let vectors = [
            (1, single_over_poison(input)),
            (0, single_over_poison(-3.0)),
        ];
        let (_, registers, _) = run(&[word], &vectors, [0; 6]);
        assert_eq!(bits_of(&registers[0]), expected, "{why}");
        assert_zero_above_the_value(&registers[0], why);
    }
}

#[test]
fn fmov_immediate_expands_at_single_width() {
    // The expansion already knew both widths; what this test holds is that the
    // decoder hands it the row's width and the store writes four bytes. A
    // double-width store of the same pattern would leave the same low word and
    // only the assertion on the bytes above would fail.
    for (word, expected, why) in [
        (0x1e2e_1000u32, 1.0f32, "fmov s0, #1.0"),
        (0x1e20_1000, 2.0, "fmov s0, #2.0"),
        (0x1e3e_1000, -1.0, "fmov s0, #-1.0"),
        (0x1e2c_1000, 0.5, "fmov s0, #0.5"),
        (0x1e3c_1000, -0.5, "fmov s0, #-0.5"),
        (0x1e2f_9000, 1.75, "fmov s0, #1.75"),
    ] {
        let (_, registers, _) = run(&[word], &[], [0; 6]);
        assert_eq!(bits_of(&registers[0]), expected.to_bits(), "{why}");
        assert_zero_above_the_value(&registers[0], why);
    }
}

#[test]
fn the_neighbouring_single_rows_are_refused_by_name() {
    // The rows on both sides of the ones this slice adds. Each shares the group
    // and the width and differs in the field that names the operation, which is
    // the kind of neighbour a decoder accepts by reading one field too few.
    for (word, name) in [
        (0x1e21_c020u32, "fsqrt s0, s1 (one-source, opcode 3)"),
        (0x1e24_4020, "frintn s0, s1 (one-source, opcode 8)"),
        (0x1e22_4820, "fmax s0, s1, s2 (two-source, opcode 4)"),
        (0x1e22_8820, "fnmul s0, s1, s2 (two-source, opcode 8)"),
        (
            0x1e21_2000,
            "fcmp s0, s1 (the comparison row, still double only)",
        ),
        (0x1ee2_0820, "fmul h0, h1, h2 (the FP16 row)"),
    ] {
        let error = decode(word, 0).expect_err("the word is not modelled");
        assert!(
            matches!(error, TranslationError::UnsupportedInstruction { .. }),
            "{name} was refused for the wrong reason: {error:?}"
        );
    }
}
