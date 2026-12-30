//! `SHRN Vd.8B, Vn.8H, #shift`: the narrowing shift `strchr` uses to fold a
//! sixteen-byte compare down to a byte per halfword, on both backends.
//!
//! The expected bytes are the manual's loop, written out here rather than taken
//! from either backend: for each lane `e`, `result[e]` is the low byte of
//! `source[e]` shifted right by `shift`, and the destination's upper half is
//! cleared because `SHRN` writes only the lower half.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const OUT: u64 = 0x9000;
const SHIFT: u8 = 4;

/// `shrn v1.8b, v2.8h, #4; str q1, [x3]; ret`.
const WORDS: [u32; 3] = [0x0f0c_8441, 0x3d80_0061, 0xd65f_03c0];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// Eight halfwords chosen so a lane taken from the wrong source, a shift by the
/// wrong amount, and a missing truncation each produce a different answer.
fn source() -> [u8; 16] {
    let mut out = [0u8; 16];
    for lane in 0..8usize {
        let value: u16 = (0x1200u16 + lane as u16 * 0x0111) | 0x00f0;
        out[lane * 2..lane * 2 + 2].copy_from_slice(&value.to_le_bytes());
    }
    out
}

/// The manual's loop: `result[e] = RShr(source[e], shift)[7:0]`, upper half zero.
fn expected() -> [u8; 16] {
    let source = source();
    let mut out = [0u8; 16];
    for lane in 0..8usize {
        let wide = u16::from_le_bytes([source[lane * 2], source[lane * 2 + 1]]);
        out[lane] = (wide >> SHIFT) as u8;
    }
    out
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(OUT, 16).expect("the buffer maps");
    memory.set_vector_register(2, source());
    memory
}

fn translated(memory: &mut GuestMemory) {
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(&WORDS)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[3] = OUT;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime.call(BODY, &mut context).expect("the body returns");
}

fn interpreted(memory: &mut GuestMemory) {
    let plan = ReferenceInterpreter::compile_at(&bytes(&WORDS), BODY).expect("the body compiles");
    plan.execute_with_state([0, 0, 0, OUT, 0, 0], memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body");
}

fn written(memory: &GuestMemory) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = memory
            .read_width(OUT + index as u64, 1)
            .expect("the buffer is mapped") as u8;
    }
    out
}

#[test]
fn the_narrowing_shift_folds_eight_halfwords_into_eight_bytes() {
    let mut memory = sandbox();
    translated(&mut memory);
    assert_eq!(
        written(&memory),
        expected(),
        "the translator's eight lanes, from the manual's loop"
    );

    let mut memory = sandbox();
    interpreted(&mut memory);
    assert_eq!(
        written(&memory),
        expected(),
        "the interpreter's eight lanes, from the manual's loop"
    );
}

#[test]
fn a_shift_of_zero_and_of_eight_both_follow_the_same_rule() {
    // The ends of the range the decoder accepts: `#8` keeps only the high byte
    // of each halfword, and `#1` keeps seven of the eight bits below it. A
    // lowering that shifted by the wrong amount is visible at both ends and not
    // only in the middle.
    for shift in [1u8, 8] {
        let word = 0x0f08_8400u32 | (((8 - shift) as u32) << 16) | 0x41;
        let mut map = CodeMap::new();
        map.insert(BODY, bytes(&[word, 0x3d80_0061, 0xd65f_03c0]))
            .expect("the body maps");
        let runtime = TranslationRuntime::new(map);
        let mut memory = sandbox();
        let mut context = GuestContext::entered_at(BODY);
        context.registers[3] = OUT;
        context.sp = memory.stack_pointer();
        context.steps = MAX_EXECUTION_STEPS as u64;
        context.memory = &mut memory;
        runtime.call(BODY, &mut context).expect("the body returns");

        let source = source();
        let mut want = [0u8; 16];
        for lane in 0..8usize {
            let wide = u16::from_le_bytes([source[lane * 2], source[lane * 2 + 1]]);
            want[lane] = (wide >> shift) as u8;
        }
        assert_eq!(
            written(&memory),
            want,
            "shift #{shift} follows the same rule"
        );
    }
}
