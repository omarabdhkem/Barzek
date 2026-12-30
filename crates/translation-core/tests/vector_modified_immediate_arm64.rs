//! `MOVI` in its 64-bit form, on both backends.
//!
//! The two forms are the same instruction with different widths: `Q=1` writes
//! all sixteen bytes of the destination, and `Q=0` writes eight and zeroes the
//! other eight. The Advanced SIMD milestone's fixtures only ever wrote the `Q=1`
//! form, which is why the `Q=0` path was never entered - it lowered to a store
//! through a null pointer and killed the host process. Found by the run-share
//! harness on its first pass over libc, in `copysignf`, whose whole body is
//! `movi v31.2s, #0; orr v0.16b, v1.16b, v31.16b; ret`.
//!
//! The expected value is the architecture's, not the engine's: `MOVI Vd.16B,
//! #0xab` fills all sixteen lanes with `0xab`, then `MOVI Vd.2S, #0` writes
//! eight zero bytes and zeroes the upper eight, so the whole register is zero.
//! `STR Qd, [Xn]` then writes those sixteen bytes in order. The test reads the
//! whole register back through memory, which is the only way to see the upper
//! half at all.
//!
//! The 64-bit form's expected bytes are derived from the word's own fields, not
//! from the decoder: `0x0f046400` has `cmode` = `0110`, `op` = 0 and `imm8` =
//! `0x80` (bits 18-16 = `100`, bits 9-5 = `00000`), which the table in the Arm
//! manual reads as a 32-bit element shifted left 24, so each of the two lanes is
//! `0x80000000` and the eight bytes written are `00 00 00 80` twice. Everything
//! above them is the upper half, which the 64-bit form zeroes.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const BUFFER: u64 = 0x8000;

/// `movi v0.16b, #0xab; movi v0.2s, #0x80, lsl #24; str q0, [x0]; ret`.
///
/// The first instruction fills the register so that the second one has
/// something to clear: a test that started from a zeroed file would pass with
/// the store missing entirely.
const WORDS: [u32; 4] = [
    0x4f05_e560, // movi v0.16b, #0xab
    0x0f04_6400, // movi v0.2s, #0x80, lsl #24
    0x3d80_0000, // str q0, [x0]
    0xd65f_03c0, // ret
];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(BUFFER, 64).expect("the buffer maps");
    memory
}

fn translated(memory: &mut GuestMemory) -> u64 {
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(&WORDS)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[0] = BUFFER;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime
        .call(BODY, &mut context)
        .expect("the translated body returns")
}

fn interpreted(memory: &mut GuestMemory) -> u64 {
    let body = bytes(&WORDS);
    let plan = ReferenceInterpreter::compile_unit(&[(BODY, &body)], BODY)
        .expect("the interpreter compiles the body");
    plan.execute_with_state([BUFFER, 0, 0, 0, 0, 0], memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body")
        .registers[0]
}

fn sixteen(memory: &GuestMemory, address: u64) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = memory
            .read_width(address + index as u64, 1)
            .expect("the buffer is mapped") as u8;
    }
    out
}

/// The sixteen bytes the 64-bit form leaves: two 32-bit lanes of `0x80000000`,
/// then eight zero bytes.
const SIXTY_FOUR_BIT_RESULT: [u8; 16] = [
    0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x80, 0, 0, 0, 0, 0, 0, 0, 0,
];

#[test]
fn the_64_bit_form_writes_eight_bytes_and_zeroes_the_upper_eight() {
    let mut memory = sandbox();
    translated(&mut memory);
    assert_eq!(
        sixteen(&memory, BUFFER),
        SIXTY_FOUR_BIT_RESULT,
        "the translator: eight bytes written, the upper eight zeroed"
    );

    let mut memory = sandbox();
    interpreted(&mut memory);
    assert_eq!(
        sixteen(&memory, BUFFER),
        SIXTY_FOUR_BIT_RESULT,
        "the interpreter: eight bytes written, the upper eight zeroed"
    );
}

#[test]
fn the_sixteen_byte_form_still_fills_every_lane() {
    // The same body without the second instruction, so the two forms are
    // distinguished by one word rather than by two different fixtures.
    let fill: [u32; 3] = [0x4f05_e560, 0x3d80_0000, 0xd65f_03c0];
    let mut memory = sandbox();
    let mut map = CodeMap::new();
    map.insert(BODY, bytes(&fill)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[0] = BUFFER;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    runtime
        .call(BODY, &mut context)
        .expect("the translated body returns");
    assert_eq!(
        sixteen(&memory, BUFFER),
        [0xab; 16],
        "the 128-bit form fills all sixteen lanes"
    );

    let mut memory = sandbox();
    let body = bytes(&fill);
    let plan = ReferenceInterpreter::compile_unit(&[(BODY, &body)], BODY)
        .expect("the interpreter compiles the body");
    plan.execute_with_state([BUFFER, 0, 0, 0, 0, 0], &mut memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body");
    assert_eq!(
        sixteen(&memory, BUFFER),
        [0xab; 16],
        "the interpreter fills all sixteen lanes too"
    );
}
