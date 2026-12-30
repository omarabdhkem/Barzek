//! `CMHS Vd.16B, Vn.16B, Vm.16B`: the unsigned "greater than or equal" compare
//! `strchr` combines with `cmeq` to find its byte, on both backends.
//!
//! The manual's rule per byte lane: all ones where `Vn`'s lane is greater than or
//! equal to `Vm`'s, zero otherwise. The pairs in the test include equal lanes and
//! lanes one apart in both directions, because those are the two places a
//! strict-greater lowering and a signed compare both look right on average.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const OUT: u64 = 0x9000;

/// `cmhs v3.16b, v1.16b, v0.16b; str q3, [x5]; ret`.
const WORDS: [u32; 3] = [0x6e20_3c23, 0x3d80_00a3, 0xd65f_03c0];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn left() -> [u8; 16] {
    [
        0x00, 0x01, 0x7f, 0x80, 0xff, 0x10, 0x10, 0x10, 0xaa, 0x55, 0xfe, 0x02, 0x03, 0x03, 0x80,
        0x7f,
    ]
}

fn right() -> [u8; 16] {
    [
        0x00, 0x02, 0x7e, 0x80, 0xfe, 0x10, 0x0f, 0x11, 0x55, 0xaa, 0xff, 0x03, 0x02, 0x03, 0x7f,
        0x80,
    ]
}

/// The manual's rule, byte by byte.
fn expected() -> [u8; 16] {
    let (left, right) = (left(), right());
    let mut out = [0u8; 16];
    for lane in 0..16usize {
        out[lane] = if left[lane] >= right[lane] {
            0xff
        } else {
            0x00
        };
    }
    out
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(OUT, 16).expect("the buffer maps");
    memory.set_vector_register(0, right());
    memory.set_vector_register(1, left());
    memory
}

fn translated(memory: &mut GuestMemory) {
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(&WORDS)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[5] = OUT;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime.call(BODY, &mut context).expect("the body returns");
}

fn interpreted(memory: &mut GuestMemory) {
    let plan = ReferenceInterpreter::compile_at(&bytes(&WORDS), BODY).expect("the body compiles");
    plan.execute_with_state([0, 0, 0, 0, 0, OUT], memory, MAX_EXECUTION_STEPS)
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
fn the_unsigned_compare_writes_a_mask_where_the_left_lane_is_not_smaller() {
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
