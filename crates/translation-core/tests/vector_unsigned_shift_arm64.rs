//! `UQSHL (register)`: an unsigned saturating shift by a per-lane signed count.
//!
//! This one is lowered through a helper rather than emitted lane by lane, so it is
//! tested twice: the semantics are tested directly in Rust, where a defect is a
//! wrong number in a unit test rather than a wrong pixel in an emulator run, and
//! the instruction is tested through both backends, where a defect in the calling
//! convention would show. A translated-only test cannot tell those two apart.

use translation_core::arm64::{Arm64Instruction, VectorOperation, decode};
use translation_core::unsigned_saturating_shift;
use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const DESTINATION: u64 = 0x9000;
const RET: u32 = 0xd65f_03c0;
const STORE: u32 = 0x3d80_0060;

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

fn body(word: u32) -> Vec<u8> {
    [word, STORE, RET]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

fn sources(left: [u8; 16], right: [u8; 16]) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(DESTINATION, 16).expect("mapped");
    memory.set_vector_register(1, left);
    memory.set_vector_register(2, right);
    memory
}

fn read_back(memory: &GuestMemory) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = memory
            .read_width(DESTINATION + index as u64, 1)
            .expect("mapped") as u8;
    }
    out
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
    read_back(&memory)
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
    read_back(&memory)
}

fn decoded_op(word: u32) -> (VectorOperation, u8) {
    match decode(word, 0).expect("the word decodes") {
        Arm64Instruction::VectorThreeSame { op, size, .. } => (op, size),
        other => panic!("decoded as {other:?}"),
    }
}

#[test]
fn a_positive_count_shifts_left_and_saturates_at_the_lane_top() {
    assert_eq!(unsigned_saturating_shift(0x01, 3, 8, false), 0x08);
    assert_eq!(
        unsigned_saturating_shift(0x80, 1, 8, false),
        0xff,
        "0x80 << 1 saturates"
    );
    assert_eq!(unsigned_saturating_shift(0x01, 7, 8, false), 0x80);
    assert_eq!(unsigned_saturating_shift(0x0001, 15, 16, false), 0x8000);
    assert_eq!(unsigned_saturating_shift(0x8000, 1, 16, false), 0xffff);
}

#[test]
fn a_negative_count_shifts_right_and_never_saturates() {
    assert_eq!(unsigned_saturating_shift(0x80, -3, 8, false), 0x10);
    assert_eq!(unsigned_saturating_shift(0xff, -1, 8, false), 0x7f);
    assert_eq!(unsigned_saturating_shift(0x8000, -8, 16, false), 0x80);
}

#[test]
fn a_count_at_or_beyond_the_width_has_a_defined_answer() {
    // Left: saturate to the largest value. Right: zero. Both are the manual's
    // rules and both are places a lane loop goes wrong silently.
    assert_eq!(unsigned_saturating_shift(0x01, 8, 8, false), 0xff);
    assert_eq!(unsigned_saturating_shift(0x01, 40, 8, false), 0xff);
    assert_eq!(unsigned_saturating_shift(0xff, -8, 8, false), 0x00);
    assert_eq!(unsigned_saturating_shift(0xff, -40, 8, false), 0x00);
}

#[test]
fn the_rounding_form_adds_half_before_shifting_right() {
    // 0x05 >> 1 rounds to 0x03, and 0x04 >> 1 stays 0x02: the rounding bit is the
    // one shifted out, so an odd value rounds up and an even one does not.
    assert_eq!(unsigned_saturating_shift(0x05, -1, 8, true), 0x03);
    assert_eq!(unsigned_saturating_shift(0x04, -1, 8, true), 0x02);
    assert_eq!(unsigned_saturating_shift(0x07, -2, 8, true), 0x02);
    // Rounding does not change the left-shift or the saturation direction.
    assert_eq!(unsigned_saturating_shift(0x01, 3, 8, true), 0x08);
    assert_eq!(unsigned_saturating_shift(0x80, 1, 8, true), 0xff);
}

#[test]
fn uqshl_register_runs_on_both_backends() {
    // U 1, opcode 01001, size 00: `uqshl v0.16b, v1.16b, v2.16b`.
    let word = three_same(1, 0b01001, 0, true, 2, 1, 0);
    assert_eq!(decoded_op(word), (VectorOperation::UnsignedShiftLeft, 1));
    let values: [u8; 16] = [
        0x01, 0x80, 0x80, 0xff, 0x01, 0x40, 0x05, 0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70,
        0x80,
    ];
    // Counts: +3, +1, -3, -1, +7, +2, -1, +8, -8, +40, 0, -40, +1, +2, +3, -7.
    let counts: [u8; 16] = [
        3, 1, 0xfd, 0xff, 7, 2, 0xff, 8, 0xf8, 40, 0, 0xd8, 1, 2, 3, 0xf9,
    ];
    let mut expected = [0u8; 16];
    for lane in 0..16 {
        let shift = i64::from(counts[lane] as i8);
        expected[lane] = unsigned_saturating_shift(u64::from(values[lane]), shift, 8, false) as u8;
    }
    assert_eq!(translated(word, values, counts), expected);
    assert_eq!(interpreted(word, values, counts), expected);
}

#[test]
fn uqshl_register_handles_sixteen_bit_lanes() {
    // U 1, opcode 01001, size 01: `uqshl v0.8h, v1.8h, v2.8h`.
    let word = three_same(1, 0b01001, 1, true, 2, 1, 0);
    assert_eq!(decoded_op(word), (VectorOperation::UnsignedShiftLeft, 2));
    let values: [u16; 8] = [
        0x0001, 0x8000, 0x00ff, 0xffff, 0x0002, 0x4000, 0x0004, 0x0000,
    ];
    let counts: [u16; 8] = [15, 1, 0xfff8, 0xfff0, 16, 2, 0xfffe, 0];
    let mut left = [0u8; 16];
    let mut right = [0u8; 16];
    let mut expected = [0u8; 16];
    for lane in 0..8 {
        left[lane * 2..lane * 2 + 2].copy_from_slice(&values[lane].to_le_bytes());
        right[lane * 2..lane * 2 + 2].copy_from_slice(&counts[lane].to_le_bytes());
        let shift = i64::from(counts[lane] as i16);
        let result = unsigned_saturating_shift(u64::from(values[lane]), shift, 16, false) as u16;
        expected[lane * 2..lane * 2 + 2].copy_from_slice(&result.to_le_bytes());
    }
    assert_eq!(translated(word, left, right), expected);
    assert_eq!(interpreted(word, left, right), expected);
}

#[test]
fn uqrshl_rounds_the_shifted_out_bit() {
    // U 1, opcode 01011, size 00: `uqrshl v0.16b, v1.16b, v2.16b`.
    let word = three_same(1, 0b01011, 0, true, 2, 1, 0);
    assert_eq!(
        decoded_op(word),
        (VectorOperation::UnsignedRoundingShiftLeft, 1)
    );
    // Values and counts chosen so every rounding case is present: an odd value
    // shifted right by one rounds up, an even one does not, and a shift by two
    // rounds on the second bit.
    let values: [u8; 16] = [
        0x05, 0x04, 0x07, 0x80, 0x01, 0xff, 0x03, 0x02, 0x10, 0x11, 0x40, 0x80, 0x09, 0x0b, 0x01,
        0xff,
    ];
    let counts: [u8; 16] = [
        0xff, 0xff, 0xfe, 0xf9, 3, 0xf8, 0xff, 0xff, 1, 0xfe, 1, 0xff, 0xfd, 0xfe, 0xf7, 0x00,
    ];
    let mut expected = [0u8; 16];
    for lane in 0..16 {
        let shift = i64::from(counts[lane] as i8);
        expected[lane] = unsigned_saturating_shift(u64::from(values[lane]), shift, 8, true) as u8;
    }
    assert_eq!(expected[0], 0x03, "5 >> 1 rounds to 3");
    assert_eq!(expected[1], 0x02, "4 >> 1 stays 2");
    assert_eq!(expected[2], 0x02, "7 >> 2 rounds to 2");
    assert_eq!(translated(word, values, counts), expected);
    assert_eq!(interpreted(word, values, counts), expected);
}

#[test]
fn uqrshl_and_uqshl_differ_only_on_the_rounding_form() {
    // The same inputs through both operations: a right shift is where they part.
    let uqshl = three_same(1, 0b01001, 0, true, 2, 1, 0);
    let uqrshl = three_same(1, 0b01011, 0, true, 2, 1, 0);
    let values: [u8; 16] = [
        0x05, 0x07, 0x03, 0x01, 0x09, 0x0b, 0x0d, 0x0f, 0x11, 0x13, 0x15, 0x17, 0x19, 0x1b, 0x1d,
        0x1f,
    ];
    let counts: [u8; 16] = [0xff; 16];
    let plain = translated(uqshl, values, counts);
    let rounded = translated(uqrshl, values, counts);
    assert_ne!(
        plain, rounded,
        "a rounding shift answers differently on odd lanes"
    );
    for lane in 0..16 {
        let value = u32::from(values[lane]);
        assert_eq!(
            u32::from(plain[lane]),
            value / 2,
            "the plain form truncates"
        );
        assert_eq!(
            u32::from(rounded[lane]),
            value.div_ceil(2),
            "the rounding form rounds up"
        );
    }
}
