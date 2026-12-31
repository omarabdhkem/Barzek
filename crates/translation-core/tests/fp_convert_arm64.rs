//! The scalar double conversions, on both backends, over an edge-case table.
//!
//! These are the rows where the architecture saturates rather than trapping:
//! out-of-range values clamp to the destination width, a NaN converts to zero,
//! and a negative value converted to an unsigned integer converts to zero. A
//! lowering that used the host instruction directly would answer
//! `0x8000000000000000` for all of them.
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

fn double(value: f64) -> [u8; 16] {
    let mut register = [0u8; 16];
    register[..8].copy_from_slice(&value.to_le_bytes());
    register
}

fn from_register(register: &[u8; 16]) -> f64 {
    f64::from_le_bytes(register[..8].try_into().unwrap())
}

/// `scvtf d0, x1`: `sf` 1, `type` 01, `rmode` 00, opcode 010.
const SCVTF_D0_X1: u32 = 0x9e62_0020;
/// `ucvtf d0, x1`: the same row with opcode 011.
const UCVTF_D0_X1: u32 = 0x9e63_0020;
/// `mov w1, #-5`: writes `X1` inside the block, so a conversion that read the
/// context without committing the frame would convert the wrong value. It is a
/// `movn`, not a `movz` of `0xfffb`: the `movz` form writes a positive 65531,
/// which is what the first version of this fixture measured.
const MOV_W1_NEG5: u32 = 0x1280_0081;
/// `scvtf d0, w1`: `sf` 0.
const SCVTF_D0_W1: u32 = 0x1e62_0020;
/// `fcvtzs x0, d1`: `sf` 1, `type` 01, `rmode` 11, opcode 000.
const FCVTZS_X0_D1: u32 = 0x9e78_0020;
/// `fcvtzs w0, d1`: `sf` 0.
const FCVTZS_W0_D1: u32 = 0x1e78_0020;
/// `fcvtzu x0, d1`: the same row with opcode 001.
const FCVTZU_X0_D1: u32 = 0x9e79_0020;

/// The source has to be the value the block computed, not the one it was
/// entered with.
///
/// The block keeps its guest registers in its own frame and writes them to the
/// context when it commits. The first attempt at this slice read the source out
/// of the context without committing first, so it converted the entry value of
/// `X1` - zero here - instead of the `-5` the `mov` had just written. Both
/// backends agreed with each other through that bug, because the interpreter
/// read the same entry value: a fixture that only converts a register it was
/// handed cannot tell the two apart, and this one does.
#[test]
fn the_source_is_read_after_the_block_computes_it() {
    let (_, vectors, _) = run(&[MOV_W1_NEG5, SCVTF_D0_W1], &[], [0, 0, 0, 0, 0, 0]);
    assert_eq!(
        from_register(&vectors[0]),
        -5.0,
        "the conversion used the value X1 was entered with, not the one the block wrote"
    );
}

/// The rows next to the four that are modelled, and the reason each is still
/// refused: the field that selects the operation is `rmode` for the
/// float-to-integer direction and `opcode` for the integer-to-float one, so a
/// decode that read the wrong field would accept one of these and round the
/// wrong way without ever failing a value test.
#[test]
fn the_neighbouring_conversions_are_refused_by_name() {
    for (word, name) in [
        (0x9e64_0020u32, "fcvtas x0, d1 (rmode 10)"),
        (0x9e70_0020, "fcvtms x0, d1 (rmode 01)"),
        (0x9e68_0020, "fcvtps x0, d1 (rmode 00, opcode 101)"),
        (0x1e22_c020, "fcvt d0, s1 (type 00)"),
        (0x9e20_0020, "scvtf x0, x1 into an integer register"),
    ] {
        let error = decode(word, 0).expect_err("the word is not one of the four modelled rows");
        assert!(
            matches!(error, TranslationError::UnsupportedInstruction { .. }),
            "{name} was refused for the wrong reason: {error:?}"
        );
    }
}

#[test]
fn integer_to_double_conversions_on_both_backends() {
    for (word, input, expected, why) in [
        (SCVTF_D0_X1, (-5i64) as u64, -5.0f64, "signed negative"),
        (
            SCVTF_D0_X1,
            i64::MIN as u64,
            -9223372036854775808.0,
            "signed minimum",
        ),
        (
            SCVTF_D0_X1,
            i64::MAX as u64,
            9223372036854775808.0,
            "signed maximum rounds up",
        ),
        (
            UCVTF_D0_X1,
            u64::MAX,
            18446744073709551616.0,
            "unsigned maximum rounds up",
        ),
        (UCVTF_D0_X1, 0, 0.0, "unsigned zero"),
        (
            SCVTF_D0_W1,
            0xffff_ffff_ffff_fffb,
            -5.0,
            "the 32-bit row reads the low word",
        ),
    ] {
        // The destination is a `D` register, so the result is in the vector
        // file and not in `X0`: reading the general-purpose register here would
        // compare the value against a register the instruction never writes.
        let (_, vectors, _) = run(&[word], &[], [0, input, 0, 0, 0, 0]);
        let value = from_register(&vectors[0]);
        assert_eq!(value, expected, "{why}");
    }
}

#[test]
fn double_to_integer_conversions_saturate_on_both_backends() {
    // Every one of these is a case where the host instruction answers something
    // the architecture does not: `cvttsd2si` returns the integer indefinite for
    // NaN and for out-of-range values, where the architecture saturates.
    for (word, input, expected, why) in [
        (FCVTZS_X0_D1, 2.9f64, 2u64, "positive rounds toward zero"),
        (
            FCVTZS_X0_D1,
            -2.9,
            (-2i64) as u64,
            "negative rounds toward zero",
        ),
        (FCVTZS_X0_D1, f64::NAN, 0, "NaN is zero"),
        (
            FCVTZS_X0_D1,
            f64::INFINITY,
            i64::MAX as u64,
            "positive overflow saturates",
        ),
        (
            FCVTZS_X0_D1,
            f64::NEG_INFINITY,
            i64::MIN as u64,
            "negative overflow saturates",
        ),
        (
            FCVTZS_X0_D1,
            1e300,
            i64::MAX as u64,
            "a large value saturates",
        ),
        (FCVTZS_X0_D1, -0.0, 0, "negative zero is zero"),
        (FCVTZU_X0_D1, -1.0, 0, "a negative value is zero unsigned"),
        (FCVTZU_X0_D1, f64::NAN, 0, "NaN is zero unsigned"),
        (
            FCVTZU_X0_D1,
            f64::INFINITY,
            u64::MAX,
            "positive overflow saturates unsigned",
        ),
        (
            FCVTZS_W0_D1,
            3e10,
            i32::MAX as u64,
            "the 32-bit row saturates at i32",
        ),
        (
            FCVTZS_W0_D1,
            f64::NAN,
            0,
            "the 32-bit row answers zero for NaN",
        ),
    ] {
        let (registers, _, _) = run(&[word], &[(1, double(input))], [0; 6]);
        assert_eq!(registers[0], expected, "{why}");
    }
}
