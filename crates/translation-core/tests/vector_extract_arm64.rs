//! `EXT`: the window that starts at a byte offset across two vector registers.
//!
//! The encoding shares the three-same group with bit 21 clear, and the low four
//! bits of its opcode field are the immediate. That is why the first test is a
//! decode test: an `ext` with `imm4` 3 presents as the bits the table maps to
//! EOR, and an instruction decoded as a plausible neighbour runs and computes
//! something instead of stopping.

use translation_core::arm64::{Arm64Instruction, VectorOperation, decode};
use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const DESTINATION: u64 = 0x9000;
const RET: u32 = 0xd65f_03c0;
const STORE: u32 = 0x3d80_0060;

/// `EXT Vd, Vn, Vm, #imm`.
fn ext(q: bool, imm4: u32, rm: u32, rn: u32, rd: u32) -> u32 {
    let q = u32::from(q);
    0x0e00_0000 | (q << 30) | (1 << 29) | (rm << 16) | (imm4 << 11) | (rn << 5) | rd
}

/// A three-same word, for the neighbour `EXT` must not be confused with.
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

fn ramps() -> ([u8; 16], [u8; 16]) {
    let mut left = [0u8; 16];
    let mut right = [0u8; 16];
    for index in 0..16 {
        left[index] = index as u8;
        right[index] = 16 + index as u8;
    }
    (left, right)
}

#[test]
fn ext_decodes_as_an_extract_and_not_as_its_neighbour() {
    // `ext v0.16b, v1.16b, v2.16b, #8`, the word the pinned busybox stops on.
    let word = 0x6e02_4020;
    match decode(word, 0).expect("the word decodes") {
        Arm64Instruction::VectorExtract {
            rd,
            rn,
            rm,
            q,
            imm4,
        } => {
            assert_eq!((rd, rn, rm), (0, 1, 2));
            assert!(q);
            assert_eq!(imm4, 8);
        }
        other => panic!("decoded as {other:?}"),
    }
    // The same opcode bits with bit 21 set are EOR, and must stay EOR: that is
    // the pair the table would confuse if it keyed on the opcode field alone.
    let eor = three_same(1, 0b00011, 0b00, true, 2, 1, 0);
    match decode(eor, 0).expect("the EOR decodes") {
        Arm64Instruction::VectorThreeSame { op, .. } => assert_eq!(op, VectorOperation::Eor),
        other => panic!("EOR decoded as {other:?}"),
    }
}

#[test]
fn ext_takes_the_window_that_starts_at_the_byte_offset() {
    let (left, right) = ramps();
    let word = ext(true, 8, 2, 1, 0);
    let expected: Vec<u8> = (8..24u8).collect();
    assert_eq!(&translated(word, left, right)[..], &expected[..]);
    assert_eq!(&interpreted(word, left, right)[..], &expected[..]);
}

#[test]
fn ext_at_offset_zero_is_the_first_source() {
    let (left, right) = ramps();
    let word = ext(true, 0, 2, 1, 0);
    assert_eq!(translated(word, left, right), left);
    assert_eq!(interpreted(word, left, right), left);
}

#[test]
fn ext_across_the_seam_reads_the_second_source() {
    // Offset 15 takes the last byte of the first source and fifteen of the
    // second, which is the case a lowering that copied from one register would
    // answer wrongly.
    let (left, right) = ramps();
    let word = ext(true, 15, 2, 1, 0);
    let mut expected = [0u8; 16];
    expected[0] = left[15];
    expected[1..].copy_from_slice(&right[..15]);
    assert_eq!(translated(word, left, right), expected);
    assert_eq!(interpreted(word, left, right), expected);
}

#[test]
fn the_sixty_four_bit_form_zeroes_the_upper_half() {
    let (left, right) = ramps();
    let word = ext(false, 4, 2, 1, 0);
    let mut expected = [0u8; 16];
    // The concatenation is the two 8-byte halves, so the window at 4 is the top
    // half of the first source and the bottom half of the second.
    expected[..4].copy_from_slice(&left[4..8]);
    expected[4..8].copy_from_slice(&right[..4]);
    let got = translated(word, left, right);
    assert_eq!(&got[..8], &expected[..8]);
    assert_eq!(&got[8..], &[0u8; 8], "the upper half is zero");
    let got = interpreted(word, left, right);
    assert_eq!(&got[..8], &expected[..8]);
    assert_eq!(&got[8..], &[0u8; 8]);
}
