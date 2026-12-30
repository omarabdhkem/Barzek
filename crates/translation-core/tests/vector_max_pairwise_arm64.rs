//! `UMAXP Vd.16B, Vn.16B, Vm.16B`: the pairwise maximum `strchr` reduces its
//! compare mask with, on both backends.
//!
//! A pairwise operation, lowered exactly rather than approximated: the manual
//! concatenates the second source's lanes and then the first source's, reads
//! each adjacent pair of that concatenation, and writes the larger. So the low
//! eight output bytes come from `Vm`'s pairs and the high eight from `Vn`'s.
//!
//! The two sources are different on purpose. With the same register in both
//! operands - which is what `strchr` does - a lowering that had the halves the
//! wrong way round would still agree with itself.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const OUT: u64 = 0x9000;

/// `umaxp v5.16b, v2.16b, v3.16b; str q5, [x5]; ret`.
///
/// `x5` and not `x6`: the interpreter's entry takes `x0..=x5`, so a body that
/// reads `x6` would have to be given its argument another way.
const WORDS: [u32; 3] = [0x6e23_a445, 0x3d80_00a5, 0xd65f_03c0];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn second_source() -> [u8; 16] {
    [
        0x01, 0x02, 0x10, 0x0f, 0x80, 0x7f, 0xff, 0x00, 0x33, 0x44, 0x00, 0x01, 0xaa, 0x55, 0x0a,
        0x0b,
    ]
}

fn first_source() -> [u8; 16] {
    [
        0xfe, 0x01, 0x00, 0xff, 0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0x05, 0x06, 0x07,
        0x08,
    ]
}

/// The manual's rule: concatenate the second source then the first, and write
/// the larger of each adjacent pair.
fn expected() -> [u8; 16] {
    let mut concatenation = [0u8; 32];
    concatenation[..16].copy_from_slice(&second_source());
    concatenation[16..].copy_from_slice(&first_source());
    let mut out = [0u8; 16];
    for lane in 0..16usize {
        out[lane] = concatenation[lane * 2].max(concatenation[lane * 2 + 1]);
    }
    out
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(OUT, 16).expect("the buffer maps");
    memory.set_vector_register(2, first_source());
    memory.set_vector_register(3, second_source());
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
fn the_pairwise_maximum_takes_the_larger_of_each_adjacent_pair() {
    let mut memory = sandbox();
    translated(&mut memory);
    assert_eq!(
        written(&memory),
        expected(),
        "the translator's sixteen bytes, from the manual's concatenation"
    );

    let mut memory = sandbox();
    interpreted(&mut memory);
    assert_eq!(
        written(&memory),
        expected(),
        "the interpreter's sixteen bytes, from the manual's concatenation"
    );
}
