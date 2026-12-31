//! `ADDP`, `UMINP` and `ORN`: the last six words the three-same class refused on
//! busybox.
//!
//! All three are lowered through one Rust helper, so each is tested through both
//! backends with lanes built by hand here: a helper that reads the two sources in
//! the wrong order, or that pairs the wrong neighbours, produces a plausible
//! vector and no error, and the only thing that catches that is an expectation
//! written out lane by lane.

use translation_core::arm64::{Arm64Instruction, VectorOperation, decode};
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

fn both(word: u32, left: [u8; 16], right: [u8; 16]) -> [u8; 16] {
    let lowered = translated(word, left, right);
    let modelled = interpreted(word, left, right);
    assert_eq!(
        lowered, modelled,
        "the two backends disagree: {lowered:?} vs {modelled:?}"
    );
    lowered
}

fn decoded_op(word: u32) -> (VectorOperation, u8) {
    match decode(word, 0).expect("the word decodes") {
        Arm64Instruction::VectorThreeSame { op, size, .. } => (op, size),
        other => panic!("decoded as {other:?}"),
    }
}

const LEFT: [u8; 16] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
const RIGHT: [u8; 16] = [
    101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116,
];

#[test]
fn addp_sums_adjacent_pairs_second_source_first() {
    let word = three_same(0, 0b10111, 0b00, true, 2, 1, 0);
    assert_eq!(decoded_op(word), (VectorOperation::AddPairwise, 1));
    // The pairwise rule reads the second source's lanes first: lanes 0..7 are
    // pairs of `Vm`, lanes 8..15 are pairs of `Vn`. Written the other way round
    // the sums are the same numbers in the wrong half, which is why the two
    // sources hold different ranges here.
    let expected: [u8; 16] = [
        101 + 102,
        103 + 104,
        105 + 106,
        107 + 108,
        109 + 110,
        111 + 112,
        113 + 114,
        115 + 116,
        1 + 2,
        3 + 4,
        5 + 6,
        7 + 8,
        9 + 10,
        11 + 12,
        13 + 14,
        15 + 16,
    ];
    assert_eq!(both(word, LEFT, RIGHT), expected);
}

#[test]
fn addp_wraps_at_the_lane_width() {
    let word = three_same(0, 0b10111, 0b00, true, 2, 1, 0);
    let left = [0xff; 16];
    let right = [0x80; 16];
    let out = both(word, left, right);
    assert_eq!(out[0], 0x00, "0x80 + 0x80 wraps to 0, not saturates");
    assert_eq!(out[15], 0xfe, "0xff + 0xff wraps to 0xfe");
}

#[test]
fn uminp_takes_the_unsigned_minimum_of_adjacent_pairs() {
    let word = three_same(1, 0b10101, 0b00, true, 2, 1, 0);
    assert_eq!(decoded_op(word), (VectorOperation::UnsignedMinPairwise, 1));
    let expected: [u8; 16] = [
        101, 103, 105, 107, 109, 111, 113, 115, 1, 3, 5, 7, 9, 11, 13, 15,
    ];
    assert_eq!(both(word, LEFT, RIGHT), expected);
    // Unsigned, not signed: 0xff is the largest byte, not minus one.
    let left = [0xff, 0x01, 0x00, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let right = [0x7f, 0x02, 0xff, 0x81, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let out = both(word, left, right);
    assert_eq!(
        out[0], 0x02,
        "the second source's first pair: min(0x7f, 0x02)"
    );
    assert_eq!(
        out[1], 0x81,
        "the second source's second pair: min(0xff, 0x81)"
    );
    assert_eq!(
        out[8], 0x01,
        "the first source's first pair: min(0xff, 0x01)"
    );
    assert_eq!(
        out[9], 0x00,
        "the first source's second pair: min(0x00, 0x80)"
    );
}

#[test]
fn orn_complements_the_second_source() {
    let word = three_same(0, 0b00011, 0b11, true, 2, 1, 0);
    assert_eq!(decoded_op(word), (VectorOperation::Orn, 8));
    let mut expected = [0u8; 16];
    for lane in 0..16 {
        expected[lane] = LEFT[lane] | !RIGHT[lane];
    }
    assert_eq!(expected[0], 0x01 | !101u8);
    assert_eq!(both(word, LEFT, RIGHT), expected);
    // The word busybox actually carries, run as it appears there.
    let carried = 0x4ee0_1c60u32;
    assert_eq!(decoded_op(carried), (VectorOperation::Orn, 8));
    let out = both(carried, LEFT, RIGHT);
    // `orn v0.16b, v3.16b, v0.16b`: rn is 3, rm and rd are 0. The harness leaves
    // registers 0 and 3 zeroed, so every byte is `0 | ~0`, a value the test can
    // state without running the emulator.
    assert_eq!(out, [0xffu8; 16], "orn of two zeroed registers is all ones");
}
