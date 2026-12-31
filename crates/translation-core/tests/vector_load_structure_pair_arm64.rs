//! `LD1 {Vt.16B, Vt2.16B}, [Xn]`: the two-register variant of the structure load,
//! which busybox's NEON `memset` opens with.
//!
//! The encoding is ARM's `LD1 (multiple structures)` no-offset class,
//! `0 Q 001100 0 L 0 mmmmm opcode size Rn Rt`, with `opcode` 1010 naming the
//! two-register variant and the second register at `Rt + 1` modulo 32. The word
//! below is `ld1 {v1.16b, v2.16b}, [x2]`; the post-index one adds `Rm` 31 and
//! advances by thirty-two.
//!
//! Three properties, and each of them is here because it is the one a plausible
//! implementation gets wrong:
//!
//!   - the second register is named by the instruction, not inferred: `Rt = 31`
//!     wraps to `V0`, and a lowering that inferred it would write `V0` for both;
//!   - both halves are read before either register is written, so a fault on the
//!     second half leaves the first register as it was;
//!   - and the same fault leaves the base unwritten, because the writeback comes
//!     after the last read and not after the first.

use translation_core::arm64::{Arm64Instruction, decode};
use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const SOURCE: u64 = 0x8000;
const DESTINATION: u64 = 0x9000;

/// `ld1 {v1.16b, v2.16b}, [x2]; str q1, [x3]; str q2, [x3, #16]; ret`.
const WORDS: [u32; 4] = [0x4c40_a041, 0x3d80_0061, 0x3d80_0462, 0xd65f_03c0];

/// The same load with the post-index form: `ld1 {v1.16b, v2.16b}, [x2], #32`.
const POST_INDEX_WORDS: [u32; 4] = [0x4cdf_a041, 0x3d80_0061, 0x3d80_0462, 0xd65f_03c0];

/// The one-register form this class already had: `ld1 {v1.16b}, [x2]`.
const ONE_REGISTER_WORD: u32 = 0x4c40_7041;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// Thirty-two bytes that are all different, so a half loaded into the wrong
/// register or read in the wrong order is visible.
fn pattern() -> Vec<u8> {
    (0..32u8).map(|index| 0x40 + index).collect()
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(SOURCE, pattern())
        .expect("the source maps");
    memory
        .map_zeroed(DESTINATION, 32)
        .expect("the destination maps");
    memory
}

fn translated(memory: &mut GuestMemory, words: &[u32]) -> (u64, Vec<u8>) {
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(words)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[2] = SOURCE;
    context.registers[3] = DESTINATION;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime.call(BODY, &mut context).expect("the body returns");
    let written = (0..32)
        .map(|offset| memory.read_width(DESTINATION + offset, 1).expect("mapped") as u8)
        .collect();
    (context.registers[2], written)
}

fn interpreted(memory: &mut GuestMemory, words: &[u32]) -> (u64, Vec<u8>) {
    let plan = ReferenceInterpreter::compile_at(&bytes(words), BODY).expect("the body compiles");
    let state = plan
        .execute_with_state(
            [0, 0, SOURCE, DESTINATION, 0, 0],
            memory,
            MAX_EXECUTION_STEPS,
        )
        .expect("the interpreter runs the body");
    let written = (0..32)
        .map(|offset| memory.read_width(DESTINATION + offset, 1).expect("mapped") as u8)
        .collect();
    (state.registers[2], written)
}

#[test]
fn the_two_register_form_names_both_registers() {
    match decode(0x4c40_a041, 0).expect("the word decodes") {
        Arm64Instruction::VectorLoadStructurePair {
            rt,
            rt2,
            rn,
            writeback,
            index,
        } => {
            assert_eq!(rt, 1, "Rt");
            assert_eq!(rt2, 2, "Rt + 1");
            assert_eq!(rn, 2, "Rn");
            assert!(!writeback, "the plain form does not write the base back");
            assert_eq!(index, None, "and names no register to advance by");
        }
        other => panic!("decoded as {other:?}"),
    }
}

#[test]
fn the_second_register_wraps_to_zero_at_thirty_one() {
    // `ld1 {v31.16b, v0.16b}, [x2]`: Rt is 31, so the second register is V0.
    match decode(0x4c40_a05f, 0).expect("the word decodes") {
        Arm64Instruction::VectorLoadStructurePair { rt, rt2, .. } => {
            assert_eq!((rt, rt2), (31, 0), "Rt + 1 modulo 32");
        }
        other => panic!("decoded as {other:?}"),
    }
}

#[test]
fn the_post_index_form_writes_the_base_back() {
    match decode(0x4cdf_a041, 0).expect("the word decodes") {
        Arm64Instruction::VectorLoadStructurePair {
            writeback, index, ..
        } => {
            assert!(writeback, "Rm 31 is the immediate post-index form");
            assert_eq!(index, None, "which advances by the fixed amount");
        }
        other => panic!("decoded as {other:?}"),
    }
}

#[test]
fn the_one_register_form_still_decodes_as_it_did() {
    match decode(ONE_REGISTER_WORD, 0).expect("the word decodes") {
        Arm64Instruction::VectorLoadStructure {
            rt,
            rn,
            bytes,
            writeback,
            index,
        } => {
            assert_eq!(rt, 1);
            assert_eq!(rn, 2);
            assert_eq!(bytes, 16, "one register, sixteen bytes");
            assert!(!writeback);
            assert_eq!(index, None);
        }
        other => panic!("decoded as {other:?}"),
    }
}

#[test]
fn the_pair_loads_two_registers_and_leaves_the_base() {
    let source = pattern();
    let (base, written) = translated(&mut sandbox(), &WORDS);
    assert_eq!(
        written, source,
        "both halves land in the order they were read"
    );
    assert_eq!(base, SOURCE, "the plain form leaves the base alone");
}

#[test]
fn the_pair_advances_the_base_by_thirty_two() {
    let (base, written) = translated(&mut sandbox(), &POST_INDEX_WORDS);
    assert_eq!(written, pattern());
    assert_eq!(base, SOURCE + 32, "two structures, thirty-two bytes");
}

#[test]
fn the_interpreter_agrees_with_the_translator() {
    let (translated_base, translated_bytes) = translated(&mut sandbox(), &POST_INDEX_WORDS);
    let (interpreted_base, interpreted_bytes) = interpreted(&mut sandbox(), &POST_INDEX_WORDS);
    assert_eq!(translated_bytes, interpreted_bytes);
    assert_eq!(translated_base, interpreted_base);
    assert_eq!(interpreted_bytes, pattern());
}

#[test]
fn a_fault_on_the_second_half_writes_neither_register_nor_the_base() {
    // Sixteen bytes of source, so the second half is outside every region.
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(SOURCE, pattern()[..16].to_vec())
        .expect("the source maps");
    memory.set_vector_register(1, [0xaa; 16]);
    memory.set_vector_register(2, [0xbb; 16]);
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(&POST_INDEX_WORDS))
        .expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[2] = SOURCE;
    context.registers[3] = DESTINATION;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    assert!(
        runtime.call(BODY, &mut context).is_err(),
        "the second half is outside every mapped region"
    );
    assert_eq!(
        context.registers[2], SOURCE,
        "the base is not written back: the writeback comes after the last read"
    );
    assert_eq!(
        memory.vector_register(1),
        [0xaa; 16],
        "and the first register is not written either, because both halves are read first"
    );
    assert_eq!(memory.vector_register(2), [0xbb; 16]);
}
