//! The two structure loads `strchr` and `strnlen` open with, on both backends:
//! `LD1 {Vt.16B}, [Xn]` and `LD1 {Vt.16B}, [Xn], #16`.
//!
//! The expected values are the architecture's. The sixteen bytes at `[Xn]` land
//! in lanes 0..=15 in memory order in both forms; the base advances by sixteen
//! only in the post-index form, because bit 23 of the word is the writeback and
//! `LD1 {Vt.16B}, [Xn]` clears it.
//!
//! This file used to assert a writeback for the plain form. That was a test
//! written from the lowering instead of from the encoding: the decoder accepted
//! only the plain form, the lowering always advanced the base, and the comment
//! here explained the advance by calling the form post-indexed. `strchr` is why
//! it matters - it keeps the aligned base in the register across its loop, so a
//! writeback the encoding never asked for skipped sixteen bytes of every
//! haystack and answered null for every match past the first vector. Nothing
//! here compares the backends to each other as the primary check - they have
//! agreed on a wrong answer before.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const SOURCE: u64 = 0x8000;
const DESTINATION: u64 = 0x9000;

/// `ld1 {v1.16b}, [x2]; str q1, [x3]; ret` - the plain form, no writeback.
const WORDS: [u32; 3] = [0x4c40_7041, 0x3d80_0061, 0xd65f_03c0];

/// `ld1 {v1.16b}, [x2], #16; str q1, [x3]; ret` - the post-index form.
const POST_INDEX_WORDS: [u32; 3] = [0x4cdf_7041, 0x3d80_0061, 0xd65f_03c0];

/// `ld1 {v1.16b}, [x2], x3; str q1, [x4]; ret` - the post-index register form.
/// `Rm` is 3, so the base advances by `x3` rather than by sixteen.
const REGISTER_INDEX_WORDS: [u32; 3] = [0x4cc3_7041, 0x3d80_0081, 0xd65f_03c0];

/// The advance the register form is given, which is deliberately not sixteen so
/// a lowering that advanced by the fixed amount would be visible.
const REGISTER_ADVANCE: u64 = 40;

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

fn translated(memory: &mut GuestMemory, words: &[u32]) -> (u64, u64) {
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
    runtime
        .call(BODY, &mut context)
        .expect("the translated body returns");
    (context.registers[2], context.registers[3])
}

fn translated_register(memory: &mut GuestMemory) -> (u64, u64) {
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(&REGISTER_INDEX_WORDS))
        .expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[2] = SOURCE;
    context.registers[3] = REGISTER_ADVANCE;
    context.registers[4] = DESTINATION;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime
        .call(BODY, &mut context)
        .expect("the translated body returns");
    (context.registers[2], context.registers[4])
}

fn interpreted_register(memory: &mut GuestMemory) -> (u64, u64) {
    let plan = ReferenceInterpreter::compile_at(&bytes(&REGISTER_INDEX_WORDS), BODY)
        .expect("the body compiles");
    let state = plan
        .execute_with_state(
            [0, 0, SOURCE, REGISTER_ADVANCE, DESTINATION, 0],
            memory,
            MAX_EXECUTION_STEPS,
        )
        .expect("the interpreter runs the body");
    (state.registers[2], state.registers[4])
}

fn interpreted(memory: &mut GuestMemory, words: &[u32]) -> (u64, u64) {
    let plan = ReferenceInterpreter::compile_at(&bytes(words), BODY).expect("the body compiles");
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
fn the_plain_structure_load_fills_sixteen_lanes_and_leaves_the_base_alone() {
    // `LD1 {Vt.16B}, [Xn]`: bit 23 clear. The bytes move; the register does not.
    for (name, run) in [
        (
            "translator",
            translated as fn(&mut GuestMemory, &[u32]) -> (u64, u64),
        ),
        (
            "interpreter",
            interpreted as fn(&mut GuestMemory, &[u32]) -> (u64, u64),
        ),
    ] {
        let mut memory = sandbox();
        let (x2, x3) = run(&mut memory, &WORDS);
        assert_eq!(
            destination(&memory),
            pattern(),
            "{name}: the sixteen bytes moved in order"
        );
        assert_eq!(
            x2, SOURCE,
            "{name}: the plain form does not advance the base"
        );
        assert_eq!(
            x3, DESTINATION,
            "{name}: the store's base is not written back"
        );
    }
}

#[test]
fn the_post_index_structure_load_fills_sixteen_lanes_and_advances_the_base() {
    // `LD1 {Vt.16B}, [Xn], #16`: bit 23 set. The bytes move and the register
    // advances by sixteen, after the load succeeded.
    for (name, run) in [
        (
            "translator",
            translated as fn(&mut GuestMemory, &[u32]) -> (u64, u64),
        ),
        (
            "interpreter",
            interpreted as fn(&mut GuestMemory, &[u32]) -> (u64, u64),
        ),
    ] {
        let mut memory = sandbox();
        let (x2, x3) = run(&mut memory, &POST_INDEX_WORDS);
        assert_eq!(
            destination(&memory),
            pattern(),
            "{name}: the sixteen bytes moved in order"
        );
        assert_eq!(
            x2,
            SOURCE + 16,
            "{name}: the post-index advanced the base by 16"
        );
        assert_eq!(
            x3, DESTINATION,
            "{name}: the store's base is not written back"
        );
    }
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

#[test]
fn the_register_form_advances_the_base_by_the_register() {
    // `LD1 {Vt.16B}, [Xn], Xm`: the same post-index encoding as the immediate
    // form, with `Rm` naming a register instead of 31. The manual gives the two
    // as one encoding split on `Rm`, so a lowering that treats them as one form
    // and always advances by the element count is wrong in exactly the way the
    // writeback bug was wrong - silently, and only where the two differ.
    for (name, run) in [
        (
            "translator",
            translated_register as fn(&mut GuestMemory) -> (u64, u64),
        ),
        (
            "interpreter",
            interpreted_register as fn(&mut GuestMemory) -> (u64, u64),
        ),
    ] {
        let mut memory = sandbox();
        let (x2, x4) = run(&mut memory);
        assert_eq!(
            destination(&memory),
            pattern(),
            "{name}: the sixteen bytes moved in order"
        );
        assert_eq!(
            x2,
            SOURCE + REGISTER_ADVANCE,
            "{name}: the base advanced by the register, not by sixteen"
        );
        assert_eq!(
            x4, DESTINATION,
            "{name}: the store's base is not written back"
        );
    }
}
