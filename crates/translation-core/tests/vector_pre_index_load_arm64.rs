//! `LDR Qt, [Xn, #imm]!`: the 128-bit pre-index load `strchr` uses to step its
//! window forward, on both backends.
//!
//! The order is the whole test: pre-index writes the base with the accessed
//! address **before** the load, and `LD1`'s post-index writes it after. A
//! lowering that swapped the two loads the right bytes and leaves the base one
//! vector out, so every later access in the body reads the wrong window and
//! nothing faults.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const WINDOW: u64 = 0x8000;
const OUT: u64 = 0x9000;
const OFFSET: i64 = 0x20;

/// `ldr q1, [x2, #0x20]!; str q1, [x3]; ret`.
const WORDS: [u32; 3] = [0x3cc2_0c41, 0x3d80_0061, 0xd65f_03c0];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// 0x40 bytes, each different, so a load from the wrong offset is visible.
fn window() -> Vec<u8> {
    (0..0x40u8).map(|index| 0x80 + index).collect()
}

/// The sixteen bytes the load must produce: those at `WINDOW + OFFSET`.
fn expected() -> [u8; 16] {
    let window = window();
    let mut out = [0u8; 16];
    out.copy_from_slice(&window[OFFSET as usize..OFFSET as usize + 16]);
    out
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(WINDOW, window())
        .expect("the window maps");
    memory.map_zeroed(OUT, 16).expect("the buffer maps");
    memory
}

fn translated(memory: &mut GuestMemory) -> u64 {
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(&WORDS)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[2] = WINDOW;
    context.registers[3] = OUT;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime.call(BODY, &mut context).expect("the body returns");
    context.registers[2]
}

fn interpreted(memory: &mut GuestMemory) -> u64 {
    let plan = ReferenceInterpreter::compile_at(&bytes(&WORDS), BODY).expect("the body compiles");
    plan.execute_with_state([0, 0, WINDOW, OUT, 0, 0], memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body")
        .registers[2]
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
fn the_pre_index_load_reads_the_moved_base_and_leaves_it_there() {
    let mut memory = sandbox();
    let x2 = translated(&mut memory);
    assert_eq!(
        written(&memory),
        expected(),
        "the translator loaded from WINDOW + 0x20"
    );
    assert_eq!(
        x2,
        WINDOW + OFFSET as u64,
        "and the base is at the address it read from, not one window on"
    );

    let mut memory = sandbox();
    let x2 = interpreted(&mut memory);
    assert_eq!(
        written(&memory),
        expected(),
        "the interpreter loaded from WINDOW + 0x20"
    );
    assert_eq!(x2, WINDOW + OFFSET as u64, "and the base moved with it");
}

#[test]
fn a_negative_offset_is_sign_extended_rather_than_read_as_a_large_positive() {
    // `ldr q1, [x2, #-0x10]!`: the same instruction with `imm9` = 0x1f0. Read
    // unsigned it would be +496, which is outside the window and faults; the
    // architecture's field is signed, so it is -16.
    let word = 0x3cdf_0c41u32;
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(&[word, 0x3d80_0061, 0xd65f_03c0]))
        .expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(WINDOW, window())
        .expect("the window maps");
    memory.map_zeroed(OUT, 16).expect("the buffer maps");
    let mut context = GuestContext::entered_at(BODY);
    context.registers[2] = WINDOW + 0x20;
    context.registers[3] = OUT;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    runtime.call(BODY, &mut context).expect("the body returns");

    let window = window();
    let mut want = [0u8; 16];
    want.copy_from_slice(&window[0x10..0x20]);
    assert_eq!(
        written(&memory),
        want,
        "the negative offset landed at WINDOW + 0x10"
    );
    assert_eq!(
        context.registers[2],
        WINDOW + 0x10,
        "and the base moved there"
    );
}
