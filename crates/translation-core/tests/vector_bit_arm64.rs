//! `BIT Vd.16B, Vn.16B, Vm.16B`: bitwise insert if true, on both backends.
//!
//! The manual's rule, and the reason this operation is not a two-source one:
//! the destination is also an input. For every bit, `Vd` takes `Vn`'s bit where
//! `Vm`'s bit is one and keeps its own where `Vm`'s bit is zero:
//! `Vd = (Vd & ~Vm) | (Vn & Vm)`.
//!
//! The three inputs are chosen so a lowering that treated the destination as a
//! pure output (the shape every other three-same operation has) produces a
//! different answer in every byte.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const OUT: u64 = 0x9000;

/// `bit v2.16b, v3.16b, v4.16b; str q2, [x5]; ret`.
const WORDS: [u32; 3] = [0x6ea4_1c62, 0x3d80_00a2, 0xd65f_03c0];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn destination() -> [u8; 16] {
    [
        0xff, 0x00, 0xaa, 0x55, 0x0f, 0xf0, 0x33, 0xcc, 0x81, 0x18, 0x24, 0x42, 0x7e, 0xe7, 0x99,
        0x66,
    ]
}

fn source() -> [u8; 16] {
    [
        0x00, 0xff, 0x55, 0xaa, 0xf0, 0x0f, 0xcc, 0x33, 0x7e, 0xe7, 0xdb, 0xbd, 0x81, 0x18, 0x66,
        0x99,
    ]
}

fn mask() -> [u8; 16] {
    [
        0x0f, 0x0f, 0xf0, 0xf0, 0xaa, 0xaa, 0x55, 0x55, 0xff, 0x00, 0x81, 0x18, 0x3c, 0xc3, 0x5a,
        0xa5,
    ]
}

/// The manual's rule, byte by byte.
fn expected() -> [u8; 16] {
    let (destination, source, mask) = (destination(), source(), mask());
    let mut out = [0u8; 16];
    for lane in 0..16usize {
        out[lane] = (destination[lane] & !mask[lane]) | (source[lane] & mask[lane]);
    }
    out
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(OUT, 16).expect("the buffer maps");
    memory.set_vector_register(2, destination());
    memory.set_vector_register(3, source());
    memory.set_vector_register(4, mask());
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
fn the_bit_insert_keeps_the_destination_where_the_mask_is_zero() {
    let mut memory = sandbox();
    translated(&mut memory);
    assert_eq!(
        written(&memory),
        expected(),
        "the translator's sixteen bytes, from the manual's rule"
    );

    let mut memory = sandbox();
    interpreted(&mut memory);
    assert_eq!(
        written(&memory),
        expected(),
        "the interpreter's sixteen bytes, from the manual's rule"
    );
}
