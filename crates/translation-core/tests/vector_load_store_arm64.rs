//! Advanced SIMD and FP load and store: how many bytes each form moves, and
//! where it moves them from.
//!
//! The decoder keyed the width on `(size, opc >= 2)` instead of on the fields
//! the encoding gives it: `opc` selects store, load, store-128 and load-128, and
//! `size` selects B, H, S and D. Every vector access in the engine therefore had
//! the wrong width, and 880 words of `libc.so.6` were the 128-bit form decoded as
//! one byte - a sixteen-byte store writing one byte, and a sixteen-byte load
//! reading one byte into a register the interpreter zero-fills, which makes the
//! wrong result look deliberate. Nothing executed vector code in a test, so
//! nothing said so.
//!
//! Each word below is built from the encoding's own fields and checked against
//! an independent disassembler before it was written down here:
//!
//!     3d804420  str q0, [x1, #0x110]      3dc04422  ldr q2, [x1, #0x110]
//!     3d444022  ldr b2, [x1, #0x110]      fd008820  str d0, [x1, #0x110]
//!     7d401023  ldr h3, [x1, #0x8]        bd001024  str s4, [x1, #0x10]
//!
//! The guard byte is 0xAA and it surrounds the access on both sides, so a store
//! that writes too much fails on the guard and a store that writes too little
//! fails on the pattern.

use translation_core::arm64::{Arm64Instruction, decode};
use translation_core::{GuestMemory, InterpreterBackend, TranslationBackend, TranslationRequest};

const GUEST_ADDRESS: u64 = 0x1000;
const DATA_ADDRESS: u64 = 0x8000;
const DATA_LEN: usize = 0x400;
const GUARD: u8 = 0xaa;
const MAX_STEPS: usize = 1_000_000;

/// `STR q0, [x1, #0x110]`: `size 111 V 01 opc imm12 Rn Rt`, opc 10 for the
/// 128-bit store, imm12 0x11 scaled by sixteen.
const STR_Q0: u32 = 0x3d80_4420;
/// `LDR q2, [x1, #0x110]`: the same fields with opc 11, the 128-bit load.
const LDR_Q2: u32 = 0x3dc0_4422;
/// `LDR b2, [x1, #0x110]`: opc 01 at size 00, imm12 0x110 scaled by one.
const LDR_B2: u32 = 0x3d44_4022;
/// `STR d0, [x1, #0x110]`: opc 00 at size 11, imm12 0x22 scaled by eight.
const STR_D0: u32 = 0xfd00_8820;
/// `LDR h3, [x1, #0x8]`: opc 01 at size 01, imm12 4 scaled by two.
const LDR_H3: u32 = 0x7d40_1023;
/// `STR s4, [x1, #0x10]`: opc 00 at size 10, imm12 4 scaled by four.
const STR_S4: u32 = 0xbd00_1024;

const RET: u32 = 0xd65f_03c0;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn guarded_memory() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(DATA_ADDRESS, vec![GUARD; DATA_LEN])
        .expect("data region");
    memory
}

/// Run one word against guarded memory and hand back the memory it left, which
/// is where both the vector registers and the data live.
fn run(word: u32, memory: GuestMemory) -> GuestMemory {
    let code = bytes(&[word, RET]);
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code: &code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = memory;
    plan.execute_with_state([0, DATA_ADDRESS, 0, 0, 0, 0], &mut memory, MAX_STEPS)
        .expect("the interpreter runs the body");
    memory
}

fn eight(memory: &GuestMemory, address: u64) -> [u8; 8] {
    memory
        .read_width(address, 8)
        .expect("a readable word")
        .to_le_bytes()
}

#[test]
fn a_128_bit_store_writes_sixteen_bytes_and_leaves_its_neighbours_alone() {
    let mut memory = guarded_memory();
    let pattern: [u8; 16] = [
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ];
    memory.set_vector_register(0, pattern);
    let memory = run(STR_Q0, memory);

    // The eight bytes before the destination are the guard, then the sixteen the
    // store wrote, then the guard again: a store of one byte fails on the second
    // half of the pattern, and a store of seventeen would fail on the guard.
    assert_eq!(
        eight(&memory, DATA_ADDRESS + 0x108),
        0xaaaa_aaaa_aaaa_aaaa_u64.to_le_bytes(),
        "the eight bytes before the destination are untouched"
    );
    assert_eq!(
        eight(&memory, DATA_ADDRESS + 0x110),
        [0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77],
        "the low eight bytes of the register are the first eight written"
    );
    assert_eq!(
        eight(&memory, DATA_ADDRESS + 0x118),
        [0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff],
        "the high eight bytes are written too"
    );
    assert_eq!(
        eight(&memory, DATA_ADDRESS + 0x120),
        0xaaaa_aaaa_aaaa_aaaa_u64.to_le_bytes(),
        "the eight bytes after the destination are untouched"
    );
}

#[test]
fn a_128_bit_load_fills_all_sixteen_bytes_of_the_register() {
    let mut memory = guarded_memory();
    for index in 0..16u8 {
        memory
            .write_width(
                DATA_ADDRESS + 0x110 + u64::from(index),
                1,
                0xf0 | u64::from(index),
            )
            .expect("a writable byte");
    }
    let memory = run(LDR_Q2, memory);
    let expected: [u8; 16] = [
        0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xfb, 0xfc, 0xfd, 0xfe,
        0xff,
    ];
    // Every byte distinct, so a load that stops after one byte cannot look like
    // a load that worked: the interpreter zeroes the rest of the register.
    assert_eq!(
        memory.vector_register(2),
        expected,
        "all sixteen bytes of V2 come from memory"
    );
    assert_eq!(
        memory.vector_register(0),
        [0u8; 16],
        "the load does not touch another register"
    );
}

#[test]
fn the_narrow_forms_move_exactly_their_own_width() {
    // One byte: the register keeps one byte and zeroes the other fifteen.
    let memory = run(LDR_B2, guarded_memory());
    let mut expected = [0u8; 16];
    expected[0] = GUARD;
    assert_eq!(memory.vector_register(2), expected, "ldr b2 moves one byte");

    // Eight bytes, and the guards either side of the destination stay.
    let mut memory = guarded_memory();
    memory.set_vector_register(0, [0x5a; 16]);
    let memory = run(STR_D0, memory);
    assert_eq!(
        eight(&memory, DATA_ADDRESS + 0x108),
        0xaaaa_aaaa_aaaa_aaaa_u64.to_le_bytes(),
        "the eight bytes before the destination are untouched"
    );
    assert_eq!(
        eight(&memory, DATA_ADDRESS + 0x110),
        [0x5a; 8],
        "str d0 writes eight bytes"
    );
    assert_eq!(
        eight(&memory, DATA_ADDRESS + 0x118),
        0xaaaa_aaaa_aaaa_aaaa_u64.to_le_bytes(),
        "the eight bytes after the destination are untouched"
    );

    // A halfword and a word, to pin the middle of the table too.
    let memory = run(LDR_H3, guarded_memory());
    let mut expected = [0u8; 16];
    expected[0] = GUARD;
    expected[1] = GUARD;
    assert_eq!(
        memory.vector_register(3),
        expected,
        "ldr h3 moves two bytes"
    );

    let mut memory = guarded_memory();
    memory.set_vector_register(4, [0x3c; 16]);
    let memory = run(STR_S4, memory);
    assert_eq!(
        eight(&memory, DATA_ADDRESS + 0x10),
        [0x3c, 0x3c, 0x3c, 0x3c, 0xaa, 0xaa, 0xaa, 0xaa],
        "str s4 writes four bytes and stops"
    );
}

#[test]
fn the_decoded_width_and_offset_are_the_ones_the_encoding_names() {
    // The width and the offset, read off the decode rather than off a run, so a
    // later change to either shows here even if the interpreter is skipped.
    for (word, width, offset, name) in [
        (STR_Q0, 16u8, 0x110i64, "str q0, [x1, #0x110]"),
        (LDR_Q2, 16, 0x110, "ldr q2, [x1, #0x110]"),
        (LDR_B2, 1, 0x110, "ldr b2, [x1, #0x110]"),
        (STR_D0, 8, 0x110, "str d0, [x1, #0x110]"),
        (LDR_H3, 2, 0x8, "ldr h3, [x1, #0x8]"),
        (STR_S4, 4, 0x10, "str s4, [x1, #0x10]"),
    ] {
        match decode(word, 0) {
            Ok(Arm64Instruction::VectorLoadStore {
                width: decoded,
                offset: decoded_offset,
                ..
            }) => {
                assert_eq!(decoded, width, "{name} is {width} bytes wide");
                assert_eq!(decoded_offset, offset, "{name} is at {offset:#x}");
            }
            other => panic!("{name} must decode as a vector load or store, got {other:?}"),
        }
    }
}

#[test]
fn the_unallocated_opc_and_size_combinations_are_refused() {
    // opc 10 and 11 are the 128-bit forms and exist only at size 00. Filling the
    // table in for the other sizes would accept words the architecture does not
    // allocate; the independent disassembler refuses both of these too.
    for word in [0x7d80_0020u32, 0xbdc0_0020] {
        assert!(
            decode(word, 0).is_err(),
            "0x{word:08x} is unallocated and must be refused"
        );
    }
}

#[test]
fn an_immediate_above_the_mask_bit_decodes_at_its_own_offset() {
    // The arm's mask used to include bit 21, which is the top bit of `imm12`:
    // every vector access with an immediate of 0x800 or more refused. The two
    // words below sit either side of that bit and are otherwise identical, and
    // both are `ldr q0, [x1, #imm12 * 16]`. The offset is asserted as well as
    // the decode, so a right mask with a wrong scale still fails.
    for (word, offset, name) in [
        (0x3ddf_f020u32, 0x7fc0i64, "ldr q0, [x1, #0x7fc0]"),
        (0x3de0_0020, 0x8000, "ldr q0, [x1, #0x8000]"),
        (0x3d9f_f020, 0x7fc0, "str q0, [x1, #0x7fc0]"),
        (0x3da0_0020, 0x8000, "str q0, [x1, #0x8000]"),
    ] {
        match decode(word, 0) {
            Ok(Arm64Instruction::VectorLoadStore {
                width: 16,
                offset: decoded,
                ..
            }) => assert_eq!(decoded, offset, "{name} is at {offset:#x}"),
            other => panic!("{name} must decode as a 128-bit vector access, got {other:?}"),
        }
    }
}
