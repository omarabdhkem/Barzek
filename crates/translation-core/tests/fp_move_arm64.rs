//! `FMOV` between the general-purpose and floating-point register files, and
//! between two floating-point registers, on both backends.
//!
//! There is one register file: an `S` register is bytes 0..4 of its `V`
//! register, a `D` register 0..8, and the 128-bit register is all sixteen bytes.
//! Two rules follow from that, and a fixture that only reads the bytes it wrote
//! cannot tell whether either one happened:
//!
//!   - a scalar write zeroes the bytes above its width, so the destination is
//!     prefilled with a non-zero byte pattern and those bytes are asserted zero
//!     afterwards. A test that checks only the low bytes passes whether or not
//!     the fill happens;
//!   - the element form writes bytes 8..16 and keeps bytes 0..8, so both halves
//!     of the destination are prefilled and the low half is asserted byte for
//!     byte against what was there.
//!
//! Both properties were wrong in the first attempt at this slice. The variant
//! carried a bool saying "the destination is a GPR", so the one-source form -
//! where both `Rn` and `Rd` index the vector file - read `X0` as its source and
//! zero-filled, and the element form read the half it was preserving from `Rn`
//! rather than from `Rd`. Hence the operand class is an enum and both write
//! paths start from the destination register.
//!
//! Every word below was built from the encoding's fields and checked against an
//! independent disassembler before it was written down here:
//!
//!     1e204022  fmov s2, s1          1e604022  fmov d2, d1
//!     9e660022  fmov x2, d1          9e670022  fmov d2, x1
//!     1e270022  fmov s2, w1          9eaf0022  fmov v2.d[1], x1
//!
//! and the neighbours that are not modelled:
//!
//!     1e260022  fmov w2, s1          9eae0022  fmov x2, v1.d[1]
//!     1ee04022  fmov h2, h1          1ee70022  fmov h2, w1
//!     1e220022  scvtf s2, w1         1e20c022  fabs s2, s1
//!     9e204022  unallocated (one-source with sf = 1)
//!     9ee04022  unallocated (one-source, FP16, sf = 1)

use translation_core::arm64::{Arm64Instruction, FpMoveForm, decode};
use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationError, TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;
const RET: u32 = 0xd65f_03c0;

/// `fmov s2, s1`: one-source group, `sf` 0, `type` 00, opcode 000000.
const FMOV_S2_S1: u32 = 0x1e20_4022;
/// `fmov d2, d1`: the same row at `type` 01.
const FMOV_D2_D1: u32 = 0x1e60_4022;
/// `fmov x2, d1`: conversion group, `sf` 1, `type` 01, `rmode` 00, opcode 110.
const FMOV_X2_D1: u32 = 0x9e66_0022;
/// `fmov d2, x1`: the same fields with opcode 111, the other direction.
const FMOV_D2_X1: u32 = 0x9e67_0022;
/// `fmov s2, w1`: `sf` 0, `type` 00, `rmode` 00, opcode 111.
const FMOV_S2_W1: u32 = 0x1e27_0022;
/// `fmov v2.d[1], x1`: `sf` 1, `type` 10, `rmode` 01, opcode 111.
const FMOV_V2_D1_X1: u32 = 0x9eaf_0022;

/// A distinct, non-zero byte in every lane of the source register.
const SOURCE: [u8; 16] = [
    0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0xfe, 0xdc, 0xba, 0x98, 0x76, 0x54, 0x32, 0x10,
];

/// A different non-zero byte in every lane of the destination, so a zero-fill
/// and a write that never happened are both visible.
const FILL: [u8; 16] = [
    0xa5, 0x5a, 0xa6, 0x6a, 0xa7, 0x7a, 0xa8, 0x8a, 0xa9, 0x9a, 0xaa, 0x0a, 0xab, 0x1b, 0xac, 0x2c,
];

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
type State = ([u64; 31], [[u8; 16]; 32]);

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
    (state.registers, vectors_of(&memory))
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
    (registers, vectors_of(memory))
}

/// Run one body on both backends from the same state, require them to agree,
/// and hand back the state so the test can assert the architecture's answer.
fn run(words: &[u32], vectors: &[(usize, [u8; 16])], arguments: [u64; 6]) -> State {
    let code = fixture(words);
    let interpreted = interpreted(&code, vectors, arguments);
    let translated = translated(&code, vectors, arguments);
    assert_eq!(
        translated.0, interpreted.0,
        "the two backends disagree about the general-purpose registers"
    );
    assert_eq!(
        translated.1, interpreted.1,
        "the two backends disagree about the vector registers"
    );
    interpreted
}

#[test]
fn a_scalar_move_zeroes_the_bytes_above_its_width() {
    // `fmov s31, s0` and `fmov d31, d0`: the destination is a different register
    // from the source, and it is prefilled, so a write that never happened and a
    // write that forgot the fill both fail here. The first attempt read `X0` as
    // the source of the `s` form, which left V31 all zeros and would have passed
    // a test that only read the low four bytes.
    for (word, width, name) in [
        (0x1e20_401f, 4, "fmov s31, s0"),
        (0x1e60_401f, 8, "fmov d31, d0"),
    ] {
        let (registers, vectors) = run(&[word], &[(0, SOURCE), (31, FILL)], [0, 0, 0, 0, 0, 0]);
        assert_eq!(
            &vectors[31][..width],
            &SOURCE[..width],
            "{name}: the low bytes are the source's"
        );
        assert_eq!(
            &vectors[31][width..],
            &[0u8; 16][..16 - width],
            "{name}: every byte above the width is zero"
        );
        assert_eq!(vectors[0], SOURCE, "{name}: the source is untouched");
        assert_ne!(
            vectors[31][..width],
            [0u8; 16][..width],
            "{name}: the value moved is not zero, so the assertion above is evidence"
        );
        assert_eq!(registers, [0u64; 31], "{name}: no GPR is written");
    }
}

#[test]
fn a_vector_to_vector_move_reads_the_source_register() {
    // Both fields index the vector file. `fmov s2, s1` is the row that failed
    // first time round: with `Rn` treated as a GPR the source came from X1 and
    // the destination was filled with zeros.
    let (registers, vectors) = run(&[FMOV_S2_S1], &[(1, SOURCE), (2, FILL)], [0; 6]);
    assert_eq!(
        vectors[2],
        [0x01, 0x23, 0x45, 0x67, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        "fmov s2, s1: four bytes moved, the other twelve zeroed"
    );
    assert_eq!(vectors[1], SOURCE, "fmov s2, s1: the source is untouched");
    assert_eq!(registers, [0u64; 31], "fmov s2, s1: no GPR is written");

    let (_, vectors) = run(&[FMOV_D2_D1], &[(1, SOURCE), (2, FILL)], [0; 6]);
    assert_eq!(
        vectors[2],
        [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0
        ],
        "fmov d2, d1: eight bytes moved, the other eight zeroed"
    );
}

#[test]
fn a_move_onto_itself_keeps_the_value_it_reads() {
    // The destination is cleared before the width is stored, so a lowering that
    // cleared it before reading the source would lose the value here and nowhere
    // else: this is the same register on both sides. `0x1e20_43ff` is `fmov s31,
    // s31`, with `Rn` = 31 at bits 9..5 and `Rd` = 31 at bits 4..0; the first
    // constant written here was `0x1e20_403f`, which is `fmov s31, s1`, so the
    // test was asserting a zero-fill against a zero source.
    let (_, vectors) = run(&[0x1e20_43ff], &[(31, SOURCE)], [0; 6]);
    assert_eq!(
        vectors[31],
        [0x01, 0x23, 0x45, 0x67, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        "fmov s31, s31 keeps its low four bytes and zeroes the rest"
    );
}

#[test]
fn a_move_into_the_high_element_keeps_the_low_half() {
    // `fmov v0.d[1], x3`: bytes 8..16 come from X3 and bytes 0..8 are the ones
    // already in V0. The first attempt preserved the low half of V[Rn] instead,
    // so the half it existed to keep was read from the wrong register.
    let value = 0x1122_3344_5566_7788_u64;
    let (registers, vectors) = run(
        &[0x9eaf_0060],
        &[(0, SOURCE), (3, FILL)],
        [0, 0, 0, value, 0, 0],
    );
    assert_eq!(
        vectors[0],
        [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33,
            0x22, 0x11
        ],
        "fmov v0.d[1], x3: the low half survives byte for byte, the high half is X3"
    );
    assert_eq!(vectors[3], FILL, "the GPR's register is not touched");
    assert_eq!(registers[3], value, "fmov v0.d[1], x3: X3 is only read");

    // The element form is not a whole-register write: a second word that moves
    // into the same element leaves the low half alone as well, which a fixture
    // that started from zero could not show.
    let (_, vectors) = run(
        &[0x9eaf_0060, 0x9eaf_00a0],
        &[(0, SOURCE), (3, FILL), (5, [0x5a; 16])],
        [0, 0, 0, value, 0, 0xdead_beef_cafe_f00d],
    );
    assert_eq!(
        &vectors[0][..8],
        &SOURCE[..8],
        "two element writes still leave the low half alone"
    );
    assert_eq!(
        &vectors[0][8..],
        &0xdead_beef_cafe_f00d_u64.to_le_bytes(),
        "the last element write wins"
    );
}

#[test]
fn a_move_from_a_vector_register_reads_its_low_half() {
    // `fmov x2, d1`: the only FP-to-GPR row this slice models.
    let (registers, vectors) = run(&[FMOV_X2_D1], &[(1, SOURCE)], [0; 6]);
    assert_eq!(
        registers[2],
        u64::from_le_bytes([0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]),
        "fmov x2, d1: the low eight bytes of V1 arrive in X2"
    );
    assert_eq!(vectors[1], SOURCE, "fmov x2, d1: the source is untouched");
}

#[test]
fn a_move_from_a_general_register_zero_fills_above_the_width() {
    // `fmov s2, w1` and `fmov d2, x1`, each onto a prefilled destination.
    let wide = 0x1122_3344_5566_7788_u64;
    let (registers, vectors) = run(&[FMOV_S2_W1], &[(2, FILL)], [0, wide, 0, 0, 0, 0]);
    assert_eq!(
        vectors[2],
        [0x88, 0x77, 0x66, 0x55, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        "fmov s2, w1: the low four bytes of W1, twelve bytes zeroed"
    );
    assert_eq!(registers[1], wide, "the source GPR is only read");

    let (_, vectors) = run(&[FMOV_D2_X1], &[(2, FILL)], [0, wide, 0, 0, 0, 0]);
    assert_eq!(
        vectors[2],
        [
            0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0, 0, 0, 0, 0, 0, 0, 0
        ],
        "fmov d2, x1: eight bytes moved, eight zeroed"
    );

    // The element row takes the same GPR and writes only the high half.
    let (_, vectors) = run(&[FMOV_V2_D1_X1], &[(2, FILL)], [0, wide, 0, 0, 0, 0]);
    assert_eq!(
        vectors[2],
        [
            0xa5, 0x5a, 0xa6, 0x6a, 0xa7, 0x7a, 0xa8, 0x8a, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33,
            0x22, 0x11
        ],
        "fmov v2.d[1], x1: the low half is the fill it started with"
    );
}

#[test]
fn the_modelled_rows_decode_to_their_operand_classes() {
    // The table, read back from the words: each row names its two fields, the
    // class the fields belong to, and the width. A bool cannot carry the third
    // class, which is what the enum is for.
    let cases: [(u32, u8, u8, FpMoveForm, u8, &str); 8] = [
        (
            FMOV_S2_S1,
            2,
            1,
            FpMoveForm::ScalarToScalar,
            4,
            "fmov s2, s1",
        ),
        (
            FMOV_D2_D1,
            2,
            1,
            FpMoveForm::ScalarToScalar,
            8,
            "fmov d2, d1",
        ),
        (FMOV_X2_D1, 2, 1, FpMoveForm::ScalarToGpr, 8, "fmov x2, d1"),
        (FMOV_D2_X1, 2, 1, FpMoveForm::GprToScalar, 8, "fmov d2, x1"),
        (FMOV_S2_W1, 2, 1, FpMoveForm::GprToScalar, 4, "fmov s2, w1"),
        (
            FMOV_V2_D1_X1,
            2,
            1,
            FpMoveForm::GprToElement,
            8,
            "fmov v2.d[1], x1",
        ),
        (0x1e26_0022, 2, 1, FpMoveForm::ScalarToGpr, 4, "fmov w2, s1"),
        (
            0x9eae_0022,
            2,
            1,
            FpMoveForm::ElementToGpr,
            8,
            "fmov x2, v1.d[1]",
        ),
    ];
    for (word, rd, rn, form, width, name) in cases {
        assert_eq!(
            decode(word, 0).unwrap_or_else(|error| panic!("{name}: {error}")),
            Arm64Instruction::FpMove {
                rd,
                rn,
                form,
                width,
            },
            "{name}"
        );
    }
}

#[test]
fn the_rows_this_slice_does_not_model_refuse() {
    // The neighbours on both sides of the modelled rows. None of them is a move
    // this engine has measured, and a decode that guessed one would move a value
    // into the wrong register file with no fault, so each has to stop the block
    // on both backends.
    let cases: [(u32, &str); 6] = [
        (0x1ee0_4022, "fmov h2, h1: the FP16 one-source row"),
        (0x1ee7_0022, "fmov h2, w1: the FP16 conversion row"),
        (0x9e20_4022, "one-source with sf = 1, which is unallocated"),
        (
            0x9ee0_4022,
            "one-source FP16 with sf = 1, which is unallocated",
        ),
        (0x1e22_0022, "scvtf s2, w1: a conversion, not a move"),
        (
            0x1e21_c022,
            "fsqrt s2, s1: a one-source operation, not a move",
        ),
    ];
    for (word, name) in cases {
        assert!(
            matches!(
                decode(word, 0),
                Err(TranslationError::UnsupportedInstruction { .. })
            ),
            "{name}: the decoder refuses it"
        );
        let code = fixture(&[word]);
        assert!(
            matches!(
                InterpreterBackend::new().translate(&TranslationRequest {
                    code: &code,
                    guest_address: GUEST_ADDRESS,
                }),
                Err(TranslationError::UnsupportedInstruction { .. })
            ),
            "{name}: the interpreter refuses it"
        );
        assert!(
            matches!(
                TranslatorBackend::new().translate(&TranslationRequest {
                    code: &code,
                    guest_address: GUEST_ADDRESS,
                }),
                Err(TranslationError::UnsupportedInstruction { .. })
            ),
            "{name}: the translator refuses it"
        );
    }
}

#[test]
fn a_move_out_of_a_narrow_vector_register_reaches_the_general_register() {
    // `fmov w2, s1`: the low four bytes out, zero-extended into X2. The mirror of
    // `fmov s2, w1`, which was modelled first; this row was refused until now.
    let (registers, vectors) = run(&[0x1e26_0022], &[(1, SOURCE)], [0; 6]);
    assert_eq!(
        registers[2], 0x6745_2301,
        "fmov w2, s1: the low four bytes, zero-extended"
    );
    assert_eq!(vectors[1], SOURCE, "the source register is untouched");
}

#[test]
fn the_high_element_move_reads_bytes_eight_to_sixteen() {
    // `fmov x2, v1.d[1]`: the high half out. The low half must not be read as
    // part of the value, and nothing is written back to the vector register.
    let (registers, vectors) = run(&[0x9eae_0022], &[(1, SOURCE)], [0; 6]);
    let expected = u64::from_le_bytes(SOURCE[8..16].try_into().expect("eight bytes"));
    assert_eq!(registers[2], expected, "fmov x2, v1.d[1]: the high half");
    assert_eq!(vectors[1], SOURCE, "the vector register is untouched");
}
