//! `CMEQ Vd.16B, Vn.16B, #0`: the compare-against-zero `strchr` builds its lane
//! mask with, on both backends.
//!
//! The expected lanes are the manual's: every lane becomes all ones where the
//! source lane is zero and all zeros where it is not. A lane is a whole byte, so
//! a comparison against `0x0000` or `0x0100` instead of `0x00` puts the mask in
//! the wrong place - the defect this test exists to catch.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const OUT: u64 = 0x9000;

/// `cmeq v2.16b, v1.16b, #0; str q2, [x3]; ret`.
const WORDS: [u32; 3] = [0x4e20_9822, 0x3d80_0062, 0xd65f_03c0];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// Zeros and non-zeros alternating, with `0x01` and `0xff` next to zeros: a
/// comparison at the wrong width sees `0x0100` and `0x0001` differently, and a
/// mask written as a bit rather than a byte is visible in every lane.
fn source() -> [u8; 16] {
    [
        0x00, 0x01, 0x00, 0xff, 0x00, 0x00, 0x7f, 0x00, 0x10, 0x00, 0x00, 0x80, 0x00, 0x02, 0x00,
        0x00,
    ]
}

/// The manual's rule, lane by lane.
fn expected() -> [u8; 16] {
    let source = source();
    let mut out = [0u8; 16];
    for lane in 0..16usize {
        out[lane] = if source[lane] == 0 { 0xff } else { 0x00 };
    }
    out
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(OUT, 16).expect("the buffer maps");
    memory.set_vector_register(1, source());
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
fn the_compare_against_zero_writes_a_whole_byte_mask_per_lane() {
    let mut memory = sandbox();
    translated(&mut memory);
    assert_eq!(
        written(&memory),
        expected(),
        "the translator's sixteen lanes, from the manual's rule"
    );

    let mut memory = sandbox();
    interpreted(&mut memory);
    assert_eq!(
        written(&memory),
        expected(),
        "the interpreter's sixteen lanes, from the manual's rule"
    );
}
