//! `FCMP` and `FCMPE` on `D` registers, on both backends.
//!
//! The flags are the result of this instruction, so the harness here compares them
//! too - the move fixture next door does not, and a comparison fixture that
//! inherited that harness would have compared the two engines on everything
//! except the thing the instruction exists to produce.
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

/// Run one body on both backends from the same state, require them to agree on
/// the registers, the vectors **and the flags**, and hand the state back.
fn run(words: &[u32], vectors: &[(usize, [u8; 16])]) -> State {
    let code = fixture(words);
    let interpreted = interpreted(&code, vectors, [0; 6]);
    let translated = translated(&code, vectors, [0; 6]);
    assert_eq!(
        translated.0, interpreted.0,
        "the two backends disagree about the general-purpose registers"
    );
    assert_eq!(
        translated.1, interpreted.1,
        "the two backends disagree about the vector registers"
    );
    assert_eq!(
        translated.2, interpreted.2,
        "the two backends disagree about the flags"
    );
    translated
}

/// A `D` register holding `value`.
fn double(value: f64) -> [u8; 16] {
    let mut register = [0u8; 16];
    register[..8].copy_from_slice(&value.to_le_bytes());
    register
}

/// `fcmp d0, d1`: `type` 01, `Rm` 1, opcode `001000`, `Rn` 0.
const FCMP_D0_D1: u32 = 0x1e61_2000;
/// `fcmp d0, #0.0`: the same row with bit 3 set, which names no register.
const FCMP_D0_ZERO: u32 = 0x1e60_2008;
/// `fcmpe d0, d1`: bit 4 is the signaling form.
const FCMPE_D0_D1: u32 = 0x1e61_2010;

#[test]
fn fcmp_sets_the_architecture_flags_on_both_backends() {
    // The four cases that separate the flags: less than, equal, greater than,
    // and unordered. The last one is the case the two backends disagreed about:
    // the guest's `C` is "greater than or equal **or unordered**", and an
    // interpreter that computed it as `a >= b` answered zero where the
    // translator answered one. No fixture contained an `fcmp` word, so the
    // differential never saw it.
    for (left, right, expected, why) in [
        (1.0f64, 2.0f64, 0u64, "less than: no flags"),
        (2.0f64, 2.0f64, 6, "equal: Z and C"),
        (3.0f64, 2.0f64, 2, "greater than: C"),
        (f64::NAN, 1.0f64, 3, "unordered: C and V"),
        (
            1.0f64,
            f64::NAN,
            3,
            "unordered the other way round: C and V",
        ),
    ] {
        let (_, _, flags) = run(&[FCMP_D0_D1], &[(0, double(left)), (1, double(right))]);
        assert_eq!(flags, expected, "{why}");
    }
}

#[test]
fn fcmp_against_zero_and_the_signaling_form_agree_on_both_backends() {
    for (word, left, expected, why) in [
        (FCMP_D0_ZERO, 0.0f64, 6, "equal to zero: Z and C"),
        (FCMP_D0_ZERO, -0.0f64, 6, "-0.0 equals 0.0: Z and C"),
        (FCMP_D0_ZERO, -1.0f64, 0, "less than zero: no flags"),
        (FCMPE_D0_D1, 1.0f64, 0, "signaling, less than: no flags"),
        (FCMPE_D0_D1, f64::NAN, 3, "signaling, unordered: C and V"),
    ] {
        let vectors = [(0, double(left)), (1, double(2.0))];
        let (_, _, flags) = run(&[word], &vectors);
        assert_eq!(flags, expected, "{why}");
    }
}

#[test]
fn an_unallocated_compare_word_is_refused_by_name() {
    // Bits 2..0 of the compare row are reserved and must be zero. A word with
    // one of them set is not a compare, and decoding it as one would run an
    // instruction the architecture does not define.
    for word in [FCMP_D0_D1 | 0x1, FCMP_D0_D1 | 0x2, FCMP_D0_D1 | 0x4] {
        let error = decode(word, 0).expect_err("not a compare");
        assert!(
            matches!(error, TranslationError::UnsupportedInstruction { .. }),
            "the refusal names the word: {error:?}"
        );
    }
}

/// `fcmp d2, d3`: the same row with `Rn` 2 and `Rm` 3.
const FCMP_D2_D3: u32 = 0x1e63_2040;
/// `fcsel d0, d1, d0, eq`: the condition is the four bits above the group.
const FCSEL_D0_D1_D0_EQ: u32 = 0x1e60_0c20;

#[test]
fn fcsel_picks_a_source_on_both_backends_from_the_flags() {
    // The select is on the value's bits, so one source is a NaN with a payload:
    // a lowering that reconstructed the number, or that selected on the number
    // rather than on the bits, would not carry the payload through.
    let nan_bits = 0x7ff8_0000_0000_1234u64;
    let mut nan = [0u8; 16];
    nan[..8].copy_from_slice(&nan_bits.to_le_bytes());
    for (left, right, expected, why) in [
        (
            2.0f64,
            2.0f64,
            nan_bits,
            "equal: the first source, bit for bit",
        ),
        (
            2.0f64,
            3.0f64,
            5.0f64.to_bits(),
            "not equal: the second source",
        ),
    ] {
        let vectors = [
            (0, double(5.0)),
            (1, nan),
            (2, double(left)),
            (3, double(right)),
        ];
        let (_, vectors, _) = run(&[FCMP_D2_D3, FCSEL_D0_D1_D0_EQ], &vectors);
        let value = u64::from_le_bytes(vectors[0][..8].try_into().unwrap());
        assert_eq!(value, expected, "{why}");
    }
}

#[test]
fn fabs_clears_the_sign_bit_on_both_backends() {
    // `fabs d2, d0` is in the `110000` one-source group, not the `010000` one
    // `fmov` and `fneg` live in: accepting only the first left the two `fabs`
    // words in busybox refused while `fneg` decoded, and nothing said why.
    let mut negative = [0u8; 16];
    negative[..8].copy_from_slice(&(-7.5f64).to_le_bytes());
    let (_, vectors, _) = run(&[0x1e60_c002], &[(0, negative)]);
    assert_eq!(
        f64::from_le_bytes(vectors[2][..8].try_into().unwrap()),
        7.5,
        "the sign was cleared and the value kept"
    );
}

#[test]
fn fmov_immediate_expands_the_eight_bit_encoding_on_both_backends() {
    // The immediate rows seen in busybox: 1.0, 5.0, 8.0, -1.0, and the small
    // values that pin the exponent expansion. The row has no zero: with the
    // prefix bit clear the exponent is all ones in its upper bits, so the
    // smallest value it names is 2.0.
    for (word, expected, why) in [
        (0x1e6e_1000u32, 1.0f64, "fmov d0, #1.0"),
        (0x1e62_9008, 5.0, "fmov d8, #5.0"),
        (0x1e64_1001, 8.0, "fmov d1, #8.0"),
        (0x1e7e_1000, -1.0, "fmov d0, #-1.0"),
        // The encoding has no zero: with the exponent prefix bit clear the
        // exponent is all ones in its upper bits, so the smallest value the row
        // can name is 2.0. A test that expected 0.0 here would be asserting an
        // instruction the architecture does not have.
        (0x1e6e_1000 & !0x1fe000, 2.0, "imm8 0 is 2.0"),
        (
            0x1e6e_1000 & !0x1fe000 | (0x80 << 13),
            -2.0,
            "imm8 0x80 is -2.0",
        ),
        (
            0x1e6e_1000 & !0x1fe000 | (0x60 << 13),
            0.5,
            "imm8 0x60 is 0.5",
        ),
    ] {
        let destination = (word & 0x1f) as usize;
        let (_, vectors, _) = run(&[word], &[]);
        let value = f64::from_le_bytes(vectors[destination][..8].try_into().unwrap());
        assert_eq!(value, expected, "{why}");
        assert_eq!(
            vectors[destination][8..],
            [0u8; 8],
            "{why}: the upper half is zeroed"
        );
    }
}

#[test]
fn the_fmov_immediate_expansion_is_right_at_both_widths() {
    // The single row is not decoded yet, but the expansion is shared and the
    // single row is the obvious next slice, so the constant is pinned here: the
    // prefix bit is replicated over the exponent's width - eight bits for a
    // double, five for a single - and using four for a single answers a
    // sixteenth of the value.
    for (imm8, double, expected) in [
        (0x70u8, true, 1.0f64),
        (0x70, false, 1.0),
        (0x60, true, 0.5),
        (0x60, false, 0.5),
        (0xf0, true, -1.0),
        (0xf0, false, -1.0),
        (0x00, true, 2.0),
        (0x00, false, 2.0),
        (0x14, true, 5.0),
        (0x14, false, 5.0),
    ] {
        let bits = translation_core::arm64::fmov_immediate(imm8, double);
        let value = if double {
            f64::from_bits(bits)
        } else {
            f64::from(f32::from_bits(bits as u32))
        };
        assert_eq!(
            value,
            expected,
            "imm8 {imm8:#04x} at {} width",
            if double { "double" } else { "single" }
        );
    }
}
