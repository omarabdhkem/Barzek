//! `UABD` and `UQSUB`, the two largest refused operations in busybox's text.
//!
//! Both are the three-same shape `Vd.T, Vn.T, Vm.T`, so the only thing that varies
//! between sizes is the lane width. The expected bytes are built lane by lane from
//! the instruction's definition, and both backends are asserted against that rather
//! than against each other.
//!
//! The case each test exists for is the one where the obvious host instruction is
//! wrong: `UABD` is `|Vn - Vm|`, so half the lanes have the second source larger and
//! a plain subtract would wrap there; `UQSUB` clamps at zero instead of wrapping.

use translation_core::arm64::{Arm64Instruction, VectorOperation, decode};
use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const DESTINATION: u64 = 0x9000;
const RET: u32 = 0xd65f_03c0;
const STORE: u32 = 0x3d80_0060;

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

fn read_back(memory: &GuestMemory) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = memory
            .read_width(DESTINATION + index as u64, 1)
            .expect("mapped") as u8;
    }
    out
}

fn decoded_op(word: u32) -> (VectorOperation, u8) {
    match decode(word, 0).expect("the word decodes") {
        Arm64Instruction::VectorThreeSame { op, size, .. } => (op, size),
        other => panic!("decoded as {other:?}"),
    }
}

/// Byte lanes where the second source is larger in half of them, so a plain
/// subtract wraps in exactly the lanes a wrong lowering would miss.
fn bytes_left() -> [u8; 16] {
    [
        0x10, 0x00, 0xff, 0x80, 0x01, 0x7f, 0x40, 0x02, 0x00, 0xff, 0x7f, 0x80, 0x10, 0x20, 0x30,
        0x40,
    ]
}

fn bytes_right() -> [u8; 16] {
    [
        0x20, 0x01, 0x01, 0x81, 0xff, 0x7e, 0x41, 0x00, 0x01, 0xfe, 0x80, 0x7f, 0x11, 0x21, 0x2f,
        0x41,
    ]
}

fn wide(lanes: [u16; 8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, lane) in lanes.iter().enumerate() {
        out[index * 2..index * 2 + 2].copy_from_slice(&lane.to_le_bytes());
    }
    out
}

fn words_left() -> [u8; 16] {
    wide([
        0x0010, 0x0000, 0xffff, 0x8000, 0x0001, 0x7fff, 0x4000, 0x0002,
    ])
}

fn words_right() -> [u8; 16] {
    wide([
        0x0020, 0x0001, 0x0001, 0x8001, 0xffff, 0x7ffe, 0x4001, 0x0000,
    ])
}

#[test]
fn uabd_is_the_absolute_difference_at_eight_bits() {
    let word = three_same(1, 0b01110, 0, true, 2, 1, 0);
    assert_eq!(
        decoded_op(word),
        (VectorOperation::UnsignedAbsoluteDifference, 1)
    );
    let mut expected = [0u8; 16];
    for (lane, byte) in expected.iter_mut().enumerate() {
        let (a, b) = (bytes_left()[lane], bytes_right()[lane]);
        *byte = a.abs_diff(b);
    }
    // Lane 0 has the second source larger; lane 1 has the first larger.
    assert_eq!(expected[0], 0x10);
    assert_eq!(expected[1], 0x01);
    assert_eq!(translated(word, bytes_left(), bytes_right()), expected);
    assert_eq!(interpreted(word, bytes_left(), bytes_right()), expected);
}

#[test]
fn uabd_is_the_absolute_difference_at_sixteen_bits() {
    let word = three_same(1, 0b01110, 1, true, 2, 1, 0);
    assert_eq!(
        decoded_op(word),
        (VectorOperation::UnsignedAbsoluteDifference, 2)
    );
    let left = [
        0x0010u16, 0x0000, 0xffff, 0x8000, 0x0001, 0x7fff, 0x4000, 0x0002,
    ];
    let right = [
        0x0020u16, 0x0001, 0x0001, 0x8001, 0xffff, 0x7ffe, 0x4001, 0x0000,
    ];
    let mut lanes = [0u16; 8];
    for lane in 0..8 {
        lanes[lane] = left[lane].abs_diff(right[lane]);
    }
    let expected = wide(lanes);
    assert_eq!(translated(word, words_left(), words_right()), expected);
    assert_eq!(interpreted(word, words_left(), words_right()), expected);
}

#[test]
fn uqsub_clamps_at_zero_at_eight_bits() {
    let word = three_same(1, 0b00101, 0, true, 2, 1, 0);
    assert_eq!(
        decoded_op(word),
        (VectorOperation::UnsignedSaturatingSub, 1)
    );
    let mut expected = [0u8; 16];
    for (lane, byte) in expected.iter_mut().enumerate() {
        let (a, b) = (bytes_left()[lane], bytes_right()[lane]);
        *byte = a.saturating_sub(b);
    }
    assert_eq!(expected[0], 0x00, "0x10 - 0x20 clamps at zero, not 0xf0");
    assert_eq!(expected[2], 0xfe, "0xff - 0x01 is not clamped");
    assert_eq!(translated(word, bytes_left(), bytes_right()), expected);
    assert_eq!(interpreted(word, bytes_left(), bytes_right()), expected);
}

#[test]
fn uqsub_clamps_at_zero_at_sixteen_bits() {
    let word = three_same(1, 0b00101, 1, true, 2, 1, 0);
    assert_eq!(
        decoded_op(word),
        (VectorOperation::UnsignedSaturatingSub, 2)
    );
    let left = [
        0x0010u16, 0x0000, 0xffff, 0x8000, 0x0001, 0x7fff, 0x4000, 0x0002,
    ];
    let right = [
        0x0020u16, 0x0001, 0x0001, 0x8001, 0xffff, 0x7ffe, 0x4001, 0x0000,
    ];
    let mut lanes = [0u16; 8];
    for lane in 0..8 {
        lanes[lane] = left[lane].saturating_sub(right[lane]);
    }
    let expected = wide(lanes);
    assert_eq!(translated(word, words_left(), words_right()), expected);
    assert_eq!(interpreted(word, words_left(), words_right()), expected);
}
