//! `LD1 {Vt.16B}, [Xn], #16`: the structure load `strchr` and `strnlen` open
//! with, on both backends.
//!
//! The expected values are the architecture's: the sixteen bytes at `[Xn]` land
//! in lanes 0..=15 in memory order, and the base advances by sixteen because the
//! form is post-indexed. Nothing here compares the backends to each other as the
//! primary check - they have agreed on a wrong answer before.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const SOURCE: u64 = 0x8000;
const DESTINATION: u64 = 0x9000;

/// `ld1 {v1.16b}, [x2]; str q1, [x3]; ret`.
const WORDS: [u32; 3] = [0x4c40_7041, 0x3d80_0061, 0xd65f_03c0];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// Sixteen bytes that are all different, so a lane read in the wrong order or
/// the wrong width is visible rather than a pattern that happens to match.
fn pattern() -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = 0x10 + index as u8;
    }
    out
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(SOURCE, pattern().to_vec())
        .expect("the source maps");
    memory
        .map_zeroed(DESTINATION, 16)
        .expect("the destination maps");
    memory
}

fn translated(memory: &mut GuestMemory) -> (u64, u64) {
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(&WORDS)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[2] = SOURCE;
    context.registers[3] = DESTINATION;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime
        .call(BODY, &mut context)
        .expect("the translated body returns");
    (context.registers[2], context.registers[3])
}

fn interpreted(memory: &mut GuestMemory) -> (u64, u64) {
    let plan = ReferenceInterpreter::compile_at(&bytes(&WORDS), BODY).expect("the body compiles");
    let state = plan
        .execute_with_state(
            [0, 0, SOURCE, DESTINATION, 0, 0],
            memory,
            MAX_EXECUTION_STEPS,
        )
        .expect("the interpreter runs the body");
    (state.registers[2], state.registers[3])
}

fn destination(memory: &GuestMemory) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = memory
            .read_width(DESTINATION + index as u64, 1)
            .expect("the destination is mapped") as u8;
    }
    out
}

#[test]
fn the_structure_load_fills_sixteen_lanes_and_advances_the_base() {
    let mut memory = sandbox();
    let (x2, x3) = translated(&mut memory);
    assert_eq!(
        destination(&memory),
        pattern(),
        "the translator moved the sixteen bytes in order"
    );
    assert_eq!(x2, SOURCE + 16, "the post-index advanced the base by 16");
    assert_eq!(x3, DESTINATION, "the store's base is not a writeback one");

    let mut memory = sandbox();
    let (x2, x3) = interpreted(&mut memory);
    assert_eq!(
        destination(&memory),
        pattern(),
        "the interpreter moved the sixteen bytes in order"
    );
    assert_eq!(x2, SOURCE + 16, "the post-index advanced the base by 16");
    assert_eq!(x3, DESTINATION, "the store's base is not a writeback one");
}

#[test]
fn the_other_arrangements_are_refused_rather_than_read_as_this_one() {
    // `ld1 {v1.8b}, [x2]` is the same instruction with the 8-byte arrangement.
    // The decoder fixes every field of the 16-byte form, so this one has to
    // refuse rather than load sixteen bytes into eight lanes.
    let word = 0x0c40_7041u32;
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(&[word, 0xd65f_03c0]))
        .expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut memory = sandbox();
    let mut context = GuestContext::entered_at(BODY);
    context.registers[2] = SOURCE;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let error = runtime
        .call(BODY, &mut context)
        .expect_err("an arrangement the decoder does not carry is refused");
    let text = error.to_string();
    assert!(
        text.contains("0xc407041") || text.contains("0x0c407041"),
        "the refusal names the word: {text}"
    );
}
