//! `CMEQ Vd.<T>, Vn.<T>, #0`: the two-register miscellaneous compare against
//! zero, in both arrangements.
//!
//! The 16-byte form was already lowered; busybox stopped on the 8-byte one at
//! `0x402fec`, word `0x0e209800`, which is the same instruction with `Q` clear.
//! The difference that matters is not the comparison but the destination: a
//! 64-bit arrangement writes eight bytes and zeroes the other eight, and a
//! lowering that wrote all sixteen would leave the old contents in the upper
//! half and still look plausible.

use translation_core::arm64::{Arm64Instruction, decode};
use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const DESTINATION: u64 = 0x9000;
const RET: u32 = 0xd65f_03c0;
const STORE: u32 = 0x3d80_0060;

fn body(word: u32) -> Vec<u8> {
    [word, STORE, RET]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

fn sources(source: [u8; 16]) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(DESTINATION, 16).expect("mapped");
    // The word names `V0` for both source and destination, which is what busybox
    // carries, so the source goes in register 0.
    memory.set_vector_register(0, source);
    memory
}

fn read_back(memory: &GuestMemory) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = memory
            .read_width(DESTINATION + index as u64, 1)
            .expect("mapped") as u8;
    }
    out
}

fn translated(word: u32, source: [u8; 16]) -> [u8; 16] {
    let mut memory = sources(source);
    let mut map = CodeMap::new();
    map.insert(BODY, body(word)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[3] = DESTINATION;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    runtime.call(BODY, &mut context).expect("the body returns");
    read_back(&memory)
}

fn interpreted(word: u32, source: [u8; 16]) -> [u8; 16] {
    let mut memory = sources(source);
    let plan = ReferenceInterpreter::compile_at(&body(word), BODY).expect("the body compiles");
    plan.execute_with_state(
        [0, 0, 0, DESTINATION, 0, 0],
        &mut memory,
        MAX_EXECUTION_STEPS,
    )
    .expect("the interpreter runs the body");
    read_back(&memory)
}

fn both(word: u32, source: [u8; 16]) -> [u8; 16] {
    let lowered = translated(word, source);
    let modelled = interpreted(word, source);
    assert_eq!(
        lowered, modelled,
        "backends disagree: {lowered:?} vs {modelled:?}"
    );
    lowered
}

/// The word busybox stopped on: `cmeq v0.8b, v0.8b, #0`.
const BUSYBOX_WORD: u32 = 0x0e20_9800;
/// The 16-byte form the engine already had: `cmeq v0.16b, v0.16b, #0`.
const WIDE_WORD: u32 = 0x4e20_9800;

#[test]
fn the_busybox_word_is_the_eight_byte_arrangement() {
    assert_eq!(
        decode(BUSYBOX_WORD, 0).expect("decodes"),
        Arm64Instruction::VectorCompareZero {
            rd: 0,
            rn: 0,
            q: false,
        }
    );
    assert_eq!(
        decode(WIDE_WORD, 0).expect("decodes"),
        Arm64Instruction::VectorCompareZero {
            rd: 0,
            rn: 0,
            q: true,
        }
    );
}

#[test]
fn zero_lanes_become_ones_and_others_zero() {
    // The upper eight bytes are `0x5a` in the source; a 64-bit arrangement does
    // not compare them and writes zeros there instead.
    let source: [u8; 16] = [
        0, 1, 0, 0, 7, 0, 0xff, 0, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a,
    ];
    let expected: [u8; 16] = [
        0xff, 0x00, 0xff, 0xff, 0x00, 0xff, 0x00, 0xff, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(both(BUSYBOX_WORD, source), expected);
}

#[test]
fn the_wide_form_compares_all_sixteen_bytes() {
    let source: [u8; 16] = [0, 1, 0, 0, 7, 0, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 3];
    let expected: [u8; 16] = [
        0xff, 0x00, 0xff, 0xff, 0x00, 0xff, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0x00,
    ];
    assert_eq!(both(WIDE_WORD, source), expected);
}

#[test]
fn the_narrow_form_zeroes_the_upper_half_that_it_did_not_write() {
    // The source's upper half is all ones, so a lowering that compared sixteen
    // bytes would write zeros there; one that left the half alone would keep the
    // ones. Only zeroing it gives zeros.
    let mut source = [0u8; 16];
    source[8..].fill(0x5a);
    let out = both(BUSYBOX_WORD, source);
    assert_eq!(&out[..8], &[0xff; 8], "eight zero lanes compare equal");
    assert_eq!(
        &out[8..],
        &[0x00; 8],
        "the upper half is zeroed, not left alone"
    );
}
