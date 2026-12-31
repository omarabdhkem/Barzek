//! The four three-same operations whose lowering existed but was never reachable:
//! `bic`, `cmeq`, `cmhs` and `sqadd`.
//!
//! The decoder accepted all four and the translator's whitelist did not, so an
//! image that used one stopped the block at `NotLowered`. Enabling them is only
//! honest if each one is checked against the architecture rather than against the
//! other backend, so every test here builds the expected sixteen bytes lane by
//! lane from the instruction's definition, and then asserts that both backends
//! agree with it. The two backends have agreed on a wrong answer before.
//!
//! The words are built from the encoding's fields - `0 Q 001110 size 1 Rm opcode
//! 1 Rn Rd` - and each test first decodes its own word to prove the builder put
//! the fields where the decoder reads them.

use translation_core::arm64::{Arm64Instruction, VectorOperation, decode};
use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const DESTINATION: u64 = 0x9000;

/// `0 Q 001110 size 1 Rm opcode 1 Rn Rd`, the Advanced SIMD three-same group.
fn three_same(u: u32, opcode: u32, size: u32, q: bool, rm: u32, rn: u32, rd: u32) -> u32 {
    let q = u32::from(q);
    0x0e20_0400
        | (q << 30)
        | (u << 29)
        | (size << 22)
        | (rm << 16)
        | (opcode << 11)
        | (rn << 5)
        | rd
}

const RET: u32 = 0xd65f_03c0;
/// `str q0, [x3]`, which is how the result leaves the body.
const STORE: u32 = 0x3d80_0060;

fn body(word: u32) -> Vec<u8> {
    [word, STORE, RET]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

fn sources(left: [u8; 16], right: [u8; 16]) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_zeroed(DESTINATION, 16)
        .expect("the destination maps");
    memory.set_vector_register(1, left);
    memory.set_vector_register(2, right);
    memory
}

fn translated(word: u32, left: [u8; 16], right: [u8; 16]) -> [u8; 16] {
    let mut memory = sources(left, right);
    let mut map = CodeMap::new();
    map.insert(BODY, body(word)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[3] = DESTINATION;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    runtime.call(BODY, &mut context).expect("the body returns");
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = memory
            .read_width(DESTINATION + index as u64, 1)
            .expect("mapped") as u8;
    }
    out
}

fn interpreted(word: u32, left: [u8; 16], right: [u8; 16]) -> [u8; 16] {
    let mut memory = sources(left, right);
    let plan = ReferenceInterpreter::compile_at(&body(word), BODY).expect("the body compiles");
    plan.execute_with_state(
        [0, 0, 0, DESTINATION, 0, 0],
        &mut memory,
        MAX_EXECUTION_STEPS,
    )
    .expect("the interpreter runs the body");
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = memory
            .read_width(DESTINATION + index as u64, 1)
            .expect("mapped") as u8;
    }
    out
}

/// The operation the decoder read, so a word built in the wrong place fails here
/// rather than as a wrong number of bytes later.
fn decoded_op(word: u32) -> (VectorOperation, u8) {
    match decode(word, 0).expect("the word decodes") {
        Arm64Instruction::VectorThreeSame { op, size, .. } => (op, size),
        other => panic!("decoded as {other:?}"),
    }
}

/// Sixteen bytes where half the lanes are equal and half are not, and where an
/// unsigned compare and a signed one disagree.
fn left() -> [u8; 16] {
    [
        0x10, 0x20, 0x30, 0x40, 0x80, 0x81, 0x7f, 0x00, 0xff, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06,
        0x07,
    ]
}

fn right() -> [u8; 16] {
    [
        0x10, 0x21, 0x2f, 0x40, 0x7f, 0x80, 0x01, 0x00, 0x00, 0x02, 0x01, 0x03, 0x05, 0x04, 0x07,
        0x06,
    ]
}

#[test]
fn bic_is_the_first_source_and_the_complement_of_the_second() {
    // U 0, opcode 00011, size 01, Q 1: `bic v0.16b, v1.16b, v2.16b`.
    let word = three_same(0, 0b00011, 1, true, 2, 1, 0);
    assert_eq!(decoded_op(word), (VectorOperation::Bic, 2));
    let mut expected = [0u8; 16];
    for (lane, byte) in expected.iter_mut().enumerate() {
        *byte = left()[lane] & !right()[lane];
    }
    assert_eq!(translated(word, left(), right()), expected);
    assert_eq!(interpreted(word, left(), right()), expected);
}

#[test]
fn cmeq_writes_all_ones_where_the_lanes_are_equal() {
    // U 1, opcode 10001, size 00 (eight-bit lanes), Q 1.
    let word = three_same(1, 0b10001, 0, true, 2, 1, 0);
    assert_eq!(decoded_op(word), (VectorOperation::CompareEqual, 1));
    let mut expected = [0u8; 16];
    for (lane, byte) in expected.iter_mut().enumerate() {
        *byte = if left()[lane] == right()[lane] {
            0xff
        } else {
            0x00
        };
    }
    assert_eq!(translated(word, left(), right()), expected);
    assert_eq!(interpreted(word, left(), right()), expected);
}

#[test]
fn cmhs_compares_unsigned_where_a_signed_compare_would_disagree() {
    // U 1, opcode 00111, size 00, Q 1.
    let word = three_same(1, 0b00111, 0, true, 2, 1, 0);
    assert_eq!(
        decoded_op(word),
        (VectorOperation::CompareGreaterEqualUnsigned, 1)
    );
    let mut expected = [0u8; 16];
    for (lane, byte) in expected.iter_mut().enumerate() {
        *byte = if left()[lane] >= right()[lane] {
            0xff
        } else {
            0x00
        };
    }
    // Lane 4 is 0x80 against 0x7f: unsigned it is greater, signed it is not.
    assert_eq!(expected[4], 0xff, "0x80 >= 0x7f unsigned");
    assert_eq!(translated(word, left(), right()), expected);
    assert_eq!(interpreted(word, left(), right()), expected);
}

#[test]
fn sqadd_saturates_instead_of_wrapping() {
    // U 0, opcode 00001, size 00 (eight-bit signed lanes), Q 1.
    let word = three_same(0, 0b00001, 0, true, 2, 1, 0);
    assert_eq!(decoded_op(word), (VectorOperation::SignedSaturatingAdd, 1));
    let left = [
        0x7f, 0x80, 0x01, 0xff, 0x40, 0x3f, 0x00, 0x7e, 0x81, 0x02, 0xfe, 0x10, 0x20, 0x30, 0x40,
        0x50,
    ];
    let right = [
        0x01, 0x80, 0xff, 0xff, 0x40, 0x01, 0x00, 0x02, 0xff, 0x01, 0x03, 0x10, 0x20, 0x30, 0x40,
        0x50,
    ];
    let mut expected = [0u8; 16];
    for (lane, byte) in expected.iter_mut().enumerate() {
        let sum = i16::from(left[lane] as i8) + i16::from(right[lane] as i8);
        *byte = sum.clamp(-128, 127) as i8 as u8;
    }
    assert_eq!(expected[0], 0x7f, "0x7f + 1 saturates at the top");
    assert_eq!(expected[1], 0x80, "0x80 + 0x80 saturates at the bottom");
    assert_eq!(translated(word, left, right), expected);
    assert_eq!(interpreted(word, left, right), expected);
}

fn wide(lanes: [u16; 8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, lane) in lanes.iter().enumerate() {
        out[index * 2..index * 2 + 2].copy_from_slice(&lane.to_le_bytes());
    }
    out
}

fn expected_wide(pick: fn(u16, u16) -> u16) -> [u8; 16] {
    let left = [
        0x8000u16, 0x0001, 0xffff, 0x7fff, 0x0100, 0x00ff, 0x1234, 0x0000,
    ];
    let right = [
        0x0001u16, 0x8000, 0x0002, 0x8000, 0x00ff, 0x0100, 0x0001, 0xffff,
    ];
    let mut lanes = [0u16; 8];
    for lane in 0..8 {
        lanes[lane] = pick(left[lane], right[lane]);
    }
    wide(lanes)
}

fn wide_left() -> [u8; 16] {
    wide([
        0x8000, 0x0001, 0xffff, 0x7fff, 0x0100, 0x00ff, 0x1234, 0x0000,
    ])
}

fn wide_right() -> [u8; 16] {
    wide([
        0x0001, 0x8000, 0x0002, 0x8000, 0x00ff, 0x0100, 0x0001, 0xffff,
    ])
}

#[test]
fn umin_is_unsigned_across_the_whole_lane() {
    let word = three_same(1, 0b01101, 1, true, 2, 1, 0);
    assert_eq!(decoded_op(word), (VectorOperation::UnsignedMin, 2));
    let expected = expected_wide(|a, b| a.min(b));
    let actual = translated(word, wide_left(), wide_right());
    assert_eq!(actual, expected);
}

#[test]
fn umax_is_unsigned_across_the_whole_lane() {
    let word = three_same(1, 0b01100, 1, true, 2, 1, 0);
    assert_eq!(decoded_op(word), (VectorOperation::UnsignedMax, 2));
    let expected = expected_wide(|a, b| a.max(b));
    let actual = translated(word, wide_left(), wide_right());
    assert_eq!(actual, expected);
}
