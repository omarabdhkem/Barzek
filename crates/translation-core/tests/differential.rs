//! Differential harness: the reference interpreter and the x86_64 translator
//! are driven over the same A64 algorithm fixtures.
//!
//! Every fixture case runs `InterpreterBackend` as the correctness oracle and
//! then `TranslatorBackend` with the same arguments and guest memory. When the
//! translator lowers the function, the returned `u64`, the complete final guest
//! register file (`X0..=X30`), `SP`, `NZCV`, and the final guest memory image
//! must all match the interpreter. When the translator does not support the
//! function yet it must return an explicit `UnsupportedInstruction` naming an
//! instruction in the fixture; a missing translation representation or any
//! other error fails the test loudly.

use translation_core::{
    CodeMap, ExecutableCode, ExecutionState, GuestMemory, InterpreterBackend, Nzcv, Options,
    TranslationBackend, TranslationError, TranslationRequest, TranslationRuntime, TranslationUnit,
    TranslatorBackend, UnitBody,
};

use translation_core::GuestContext;

const ARRAY_ADDRESS: u64 = 0x1000;
const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;

// A64 fixture bodies reused from the proxy-bridge algorithm tests
// (`crates/proxy-bridge/tests/e2e_v04_algorithms.rs`).

const FIBONACCI: &[u32] = &[
    0xd280_0001, // movz x1, #0
    0xd280_0022, // movz x2, #1
    0xd280_0003, // movz x3, #0
    0xd280_0025, // movz x5, #1
    0xeb03_001f, // cmp x0, x3
    0x5400_00c0, // b.eq +0x18
    0x8b02_0024, // add x4, x1, x2
    0xaa02_03e1, // mov x1, x2
    0xaa04_03e2, // mov x2, x4
    0xcb05_0000, // sub x0, x0, x5
    0x17ff_fffa, // b -0x18
    0xaa01_03e0, // mov x0, x1
    0xd65f_03c0, // ret
];

const ARRAY_SUM: &[u32] = &[
    0xd280_0003, // movz x3, #0
    0xd280_0025, // movz x5, #1
    0xb400_00a1, // cbz x1, +0x14
    0xf840_8402, // ldr x2, [x0], #8
    0x8b02_0063, // add x3, x3, x2
    0xcb05_0021, // sub x1, x1, x5
    0xb5ff_ffa1, // cbnz x1, -0x0c
    0xaa03_03e0, // mov x0, x3
    0xd65f_03c0, // ret
];

const HASH_MIX: &[u32] = &[
    0xd293_c6e1, // movz x1, #0x9e37
    0xca01_0000, // eor x0, x0, x1
    0xd280_01a4, // movz x4, #13
    0x9ac4_2000, // lsl x0, x0, x4
    0xd28f_fd62, // movz x2, #0x7feb
    0xca02_0000, // eor x0, x0, x2
    0xd280_00e4, // movz x4, #7
    0x9ac4_2400, // lsr x0, x0, x4
    0xd280_1fe3, // movz x3, #0xff
    0x8a03_0000, // and x0, x0, x3
    0xd65f_03c0, // ret
];

const STACK_FRAME: &[u32] = &[
    0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
    0x9100_03fd, // add x29, sp, #0
    0xd280_0540, // movz x0, #42
    0xa8c1_7bfd, // ldp x29, x30, [sp], #16
    0xd65f_03c0, // ret
];

const NESTED_CALL: &[u32] = &[
    0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
    0x9400_0003, // bl +12
    0xa8c1_7bfd, // ldp x29, x30, [sp], #16
    0xd65f_03c0, // ret
    0xd280_0f60, // movz x0, #123
    0xd65f_03c0, // ret
];

const MEMORY_COPY: &[u32] = &[
    0xf940_0422, // ldr x2, [x1, #8]
    0xf900_0822, // str x2, [x1, #16]
    0xaa02_03e0, // mov x0, x2
    0xd65f_03c0, // ret
];

const SUM_SIX: &[u32] = &[
    0x8b01_0000, // add x0, x0, x1
    0x8b02_0000, // add x0, x0, x2
    0x8b03_0000, // add x0, x0, x3
    0x8b04_0000, // add x0, x0, x4
    0x8b05_0000, // add x0, x0, x5
    0xd65f_03c0, // ret
];

const BIT_BRANCHES: &[u32] = &[
    0xd280_0001, // movz x1, #0
    0x3618_0040, // tbz x0, #3, +8
    0xd280_0021, // movz x1, #1
    0xb7f8_0040, // tbnz x0, #63, +8
    0x9100_0821, // add x1, x1, #2
    0xaa01_03e0, // mov x0, x1
    0xd65f_03c0, // ret
];

const COMPARE_IMMEDIATE: &[u32] = &[
    0xf100_141f, // cmp x0, #5
    0x5400_006a, // b.ge +12
    0xd280_0020, // movz x0, #1
    0x1400_0005, // b +20
    0x5400_0061, // b.ne +12
    0xd280_0000, // movz x0, #0
    0x1400_0002, // b +8
    0xd280_0040, // movz x0, #2
    0xd65f_03c0, // ret
];

const WIDE_MOVE_32_SEQUENCE: &[u32] = &[
    0x529f_ffe0, // mov w0, #0xffff
    0x72bf_ffe0, // movk w0, #0xffff, lsl #16
    0x9100_0400, // add x0, x0, #1
    0x5280_1fe2, // mov w2, #0xff
    0x72a0_1542, // movk w2, #0xaa, lsl #16
    0x8b02_0000, // add x0, x0, x2
    0xd65f_03c0, // ret
];

const HINT_SEQUENCE: &[u32] = &[
    0xd503_245f, // bti c
    0xd503_201f, // nop
    0xd503_233f, // paciasp
    0xd503_23bf, // autiasp
    0x9100_0400, // add x0, x0, #1
    0xd503_20ff, // xpaclri
    0xd65f_03c0, // ret
];

const CONDITION_MATRIX: &[u32] = &[
    0xd280_0002, // movz x2, #0
    0xeb01_001f, // cmp x0, x1
    0x5400_0040, // b.eq +8
    0x1400_0002, // b +8
    0x9100_0442, // add x2, x2, #1
    0x5400_0041, // b.ne +8
    0x1400_0002, // b +8
    0x9100_0842, // add x2, x2, #2
    0x5400_0042, // b.hs +8
    0x1400_0002, // b +8
    0x9100_1042, // add x2, x2, #4
    0x5400_0043, // b.lo +8
    0x1400_0002, // b +8
    0x9100_2042, // add x2, x2, #8
    0x5400_004b, // b.lt +8
    0x1400_0002, // b +8
    0x9100_4042, // add x2, x2, #16
    0x5400_004d, // b.le +8
    0x1400_0002, // b +8
    0x9100_8042, // add x2, x2, #32
    0x5400_004c, // b.gt +8
    0x1400_0002, // b +8
    0x9101_0042, // add x2, x2, #64
    0x5400_004a, // b.ge +8
    0x1400_0002, // b +8
    0x9102_0042, // add x2, x2, #128
    0x5400_0044, // b.mi +8
    0x1400_0002, // b +8
    0x9104_0042, // add x2, x2, #256
    0x5400_0045, // b.pl +8
    0x1400_0002, // b +8
    0x9108_0042, // add x2, x2, #512
    0x5400_0046, // b.vs +8
    0x1400_0002, // b +8
    0x9110_0042, // add x2, x2, #1024
    0x5400_0047, // b.vc +8
    0x1400_0002, // b +8
    0x9120_0042, // add x2, x2, #2048
    0x5400_0048, // b.hi +8
    0x1400_0002, // b +8
    0x9140_0442, // add x2, x2, #4096 (lsl #12)
    0x5400_0049, // b.ls +8
    0x1400_0002, // b +8
    0x9140_0842, // add x2, x2, #8192 (lsl #12)
    0x5400_004f, // b.nv +8 (always taken)
    0x1400_0002, // b +8
    0x9140_1042, // add x2, x2, #16384
    0xaa02_03e0, // mov x0, x2
    0xd65f_03c0, // ret
];

struct FixtureCase {
    label: String,
    arguments: [u64; 6],
    memory: GuestMemory,
    expected: u64,
    /// Which register the case asserts. Defaults to X0, the ABI return value.
    result_register: u8,
}

struct Fixture {
    name: &'static str,
    code: &'static [u32],
    cases: Vec<FixtureCase>,
}

struct ObservedRun {
    state: ExecutionState,
    memory: GuestMemory,
}

fn register_offset_memory() -> GuestMemory {
    let mut memory = GuestMemory::new().unwrap();
    let bytes: Vec<u8> = (0..64u16).map(|index| (0x80 + index) as u8).collect();
    memory.map_region(0x1000, bytes).unwrap();
    memory
}

fn fixtures() -> Vec<Fixture> {
    let mut sized_memory = GuestMemory::new().unwrap();
    sized_memory.map_region(0x1000, vec![0xff; 16]).unwrap();
    Vec::from([
        Fixture {
            name: "multiply-mix",
            code: &[
                0x9b01_7c06, // mul x6, x0, x1
                0x9b03_1047, // madd x7, x2, x3, x4
                0x9b02_9008, // msub x8, x0, x2, x4
                0x9bc1_7c09, // umulh x9, x0, x1
                0x93c1_200a, // extr x10, x0, x1, #8
                0xca07_00c0, // eor x0, x6, x7
                0xca08_0000, // eor x0, x0, x8
                0xca09_0000, // eor x0, x0, x9
                0xca0a_0000, // eor x0, x0, x10
                0xd65f_03c0, // ret
            ],
            cases: vec![
                // Worked out by hand, so a reference that is wrong the same way
                // the engine is cannot make this case agree with itself.
                FixtureCase {
                    label: "small operands, no high half".to_string(),
                    arguments: [3, 5, 7, 11, 100, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x0300_0000_0000_00f1,
                    result_register: 0,
                },
                multiply_mix_case(
                    u64::MAX,
                    u64::MAX,
                    0x1234_5678_9abc_def0,
                    0x0fed_cba9_8765_4321,
                    42,
                ),
                multiply_mix_case(1 << 63, 4, 3, 5, 7),
                multiply_mix_case(0, 9, 8, 7, 6),
            ],
        },
        Fixture {
            name: "extract-edges",
            code: &[
                0x93c1_0006, // extr x6, x0, x1, #0
                0x93c1_fc07, // extr x7, x0, x1, #63
                0x93c2_4448, // ror x8, x2, #17
                0xca07_00c0, // eor x0, x6, x7
                0xca08_0000, // eor x0, x0, x8
                0xd65f_03c0, // ret
            ],
            cases: vec![
                extract_edges_case(u64::MAX, 1, 0x1234_5678_9abc_def0),
                extract_edges_case(0, 0, 0),
                extract_edges_case(0x8000_0000_0000_0000, u64::MAX, 1),
            ],
        },
        Fixture {
            name: "conditional-select",
            code: &[
                0x7100_0003, // subs w3, w0, #0
                0x1a82_0020, // csel w0, w1, w2, eq
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "condition fails takes the second register".to_string(),
                    arguments: [5, 0x11, 0x22, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x22,
                    result_register: 0,
                },
                FixtureCase {
                    label: "condition holds takes the first register".to_string(),
                    arguments: [0, 0x11, 0x22, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x11,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "conditional-select-increment-distinct-destination",
            code: &[
                0x71000004,  // subs w4, w0, #0
                0x1a820423,  // csinc w3, w1, w2, eq
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "condition holds writes the first register".to_string(),
                    arguments: [0, 0x11, 0x22, 0x33, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x11,
                    result_register: 3,
                },
                FixtureCase {
                    label: "condition fails writes the second register plus one".to_string(),
                    arguments: [5, 0x11, 0x22, 0x33, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x23,
                    result_register: 3,
                },
            ],
        },
        Fixture {
            name: "conditional-select-invert-distinct-destination",
            code: &[
                0x71000004,  // subs w4, w0, #0
                0x5a820023,  // csinv w3, w1, w2, eq
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "condition holds writes the first register".to_string(),
                    arguments: [0, 0x11, 0x22, 0x33, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x11,
                    result_register: 3,
                },
                FixtureCase {
                    label: "condition fails writes the inverted second register".to_string(),
                    arguments: [5, 0x11, 0x22, 0x33, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0xffffffdd,
                    result_register: 3,
                },
            ],
        },
        Fixture {
            name: "conditional-select-negate-distinct-destination",
            code: &[
                0x71000004,  // subs w4, w0, #0
                0x5a820423,  // csneg w3, w1, w2, eq
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "condition holds writes the first register".to_string(),
                    arguments: [0, 0x11, 0x22, 0x33, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x11,
                    result_register: 3,
                },
                FixtureCase {
                    label: "condition fails writes the negated second register".to_string(),
                    arguments: [5, 0x11, 0x22, 0x33, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0xffffffde,
                    result_register: 3,
                },
            ],
        },
        Fixture {
            name: "conditional-select-distinct-destination",
            code: &[
                0x7100_0004, // subs w4, w0, #0
                0x1a82_0023, // csel w3, w1, w2, eq
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "condition holds writes the first register".to_string(),
                    arguments: [0, 0x11, 0x22, 0x33, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x11,
                    result_register: 3,
                },
                FixtureCase {
                    label: "condition fails writes the second register".to_string(),
                    arguments: [5, 0x11, 0x22, 0x33, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x22,
                    result_register: 3,
                },
            ],
        },
        Fixture {
            name: "conditional-select-increment",
            code: &[
                0x7100_0003, // subs w3, w0, #0
                0x9a82_1420, // csinc x0, x1, x2, ne
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "condition holds takes the first register".to_string(),
                    arguments: [5, 0x11, 0x22, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x11,
                    result_register: 0,
                },
                FixtureCase {
                    label: "condition fails increments the second register".to_string(),
                    arguments: [0, 0x11, 0x22, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x23,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "conditional-select-invert",
            code: &[
                0x7100_0003, // subs w3, w0, #0
                0xda821020,  // csinv x0, x1, x2, ne
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "condition holds takes the first register".to_string(),
                    arguments: [5, 0x11, 0x22, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x11,
                    result_register: 0,
                },
                FixtureCase {
                    label: "condition fails inverts the second register".to_string(),
                    arguments: [0, 0x11, 0x22, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0xffff_ffff_ffff_ffdd,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "conditional-select-negate",
            code: &[
                0x7100_0003, // subs w3, w0, #0
                0xda82_1420, // csneg x0, x1, x2, ne
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "condition holds takes the first register".to_string(),
                    arguments: [5, 0x11, 0x22, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x11,
                    result_register: 0,
                },
                FixtureCase {
                    label: "condition fails negates the second register".to_string(),
                    arguments: [0, 0x11, 0x22, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0xffff_ffff_ffff_ffde,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "sized-memory",
            code: &[
                0xf9000020, // str x0, [x1]
                0x39400422, // ldrb w2, [x1, #1]
                0x79400423, // ldrh w3, [x1, #2]
                0xb9400424, // ldr w4, [x1, #4]
                0x39002020, // strb w0, [x1, #8]
                0x79001420, // strh w0, [x1, #10]
                0xf9400420, // ldr x0, [x1, #8]
                0xd65f03c0, // ret
            ],
            cases: vec![FixtureCase {
                label: "byte, halfword and word accesses".to_string(),
                arguments: [0x1234_5678_9abc_def1, 0x1000, 0, 0, 0, 0],
                memory: sized_memory.clone(),
                expected: 0xffff_ffff_def1_fff1,
                result_register: 0,
            }],
        },
        Fixture {
            name: "register-offset-memory",
            code: &[
                0xf861_7806, // ldr x6, [x0, x1, lsl #3]
                0xf821_7802, // str x2, [x0, x1, lsl #3]
                0xf861_7806, // ldr x6, [x0, x1, lsl #3]
                0x3861_6807, // ldrb w7, [x0, x1]
                0xca07_00c0, // eor x0, x6, x7
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "load, store and byte load share one index register".to_string(),
                    arguments: [0x1000, 1, 0x1122_3344_5566_7788, 0, 0, 0],
                    memory: register_offset_memory(),
                    expected: 0x1122_3344_5566_7709,
                    result_register: 0,
                },
                FixtureCase {
                    label: "zero index overwrites the loaded word".to_string(),
                    arguments: [0x1000, 0, 0xdead_beef_cafe_babe, 0, 0, 0],
                    memory: register_offset_memory(),
                    expected: 0xdead_beef_cafe_ba00,
                    result_register: 0,
                },
                FixtureCase {
                    label: "large index stays inside the mapped region".to_string(),
                    arguments: [0x1000, 7, 0, 0, 0, 0],
                    memory: register_offset_memory(),
                    expected: 0x87,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "register-offset-extend",
            code: &[
                0xaa04_03e9, // mov x9, x4
                0xaa01_03ea, // mov x10, x1
                0xaa01_03eb, // mov x11, x1
                0xaa02_03ec, // mov x12, x2
                0xaa03_03ed, // mov x13, x3
                0xaa05_03f1, // mov x17, x5
                0xf869_6806, // ldr x6, [x0, x9]
                0xf82d_580c, // str x12, [x0, w13, uxtw #3]
                0xb8ab_d80a, // ldrsw x10, [x0, w11, sxtw #2]
                0x7871_6810, // ldrh w16, [x0, x17]
                0xca0a_00c0, // eor x0, x6, x10
                0xca10_0000, // eor x0, x0, x16
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "uxtw store and sxtw load share a base".to_string(),
                    arguments: [0x1000, 0, 0x0102_0304_0506_0708, 1, 8, 4],
                    memory: register_offset_memory(),
                    expected: 0x7071_7273_0808_8d8c,
                    result_register: 0,
                },
                FixtureCase {
                    label: "negative sxtw index reaches below the base".to_string(),
                    arguments: [0x1008, 0xffff_ffff_ffff_fffe, 0, 0, 0, 0],
                    memory: register_offset_memory(),
                    expected: 0x7071_7273_0808_0808,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "add-sub-immediate-32",
            code: &[
                0x1100_0401, // add w1, w0, #1
                0x5100_0822, // sub w2, w1, #2
                0x1140_0443, // add w3, w2, #0x1000
                0x1100_0060, // add w0, w3, #0
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "wraps and truncates to the low word".to_owned(),
                    arguments: [0xffff_ffff_ffff_fffe, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x0ffd,
                    result_register: 0,
                },
                FixtureCase {
                    label: "keeps the low word of a wide argument".to_owned(),
                    arguments: [0x1234_5678_9abc_def1, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x9abc_eef0,
                    result_register: 0,
                },
                FixtureCase {
                    label: "zero word still carries through the chain".to_owned(),
                    arguments: [0, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x0fff,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "cmp-immediate-32",
            code: &[
                0x7100_041f, // cmp w0, #1
                0x5400_0040, // b.eq +8
                0xd65f_03c0, // ret
                0x1100_0800, // add w0, w0, #2
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "equal takes the branch".to_owned(),
                    arguments: [1, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 3,
                    result_register: 0,
                },
                FixtureCase {
                    label: "compares only the low word".to_owned(),
                    arguments: [0x1_0000_0001, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 3,
                    result_register: 0,
                },
                FixtureCase {
                    label: "not equal falls through".to_owned(),
                    arguments: [0, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            // The other flag-setting form of a compare: compilers emit ADDS
            // with the zero register as often as SUBS. Carry means the opposite
            // thing in the two, so a folded operation branches the wrong way.
            name: "cmp-immediate-add-32",
            code: &[
                0x3100_041f, // adds wzr, w0, #1
                0x5400_0042, // b.hs +8
                0xd65f_03c0, // ret
                0x1100_0800, // add w0, w0, #2
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "adding one to the top word carries".to_owned(),
                    arguments: [0xffff_ffff, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 1,
                    result_register: 0,
                },
                FixtureCase {
                    label: "adding one below the top does not carry".to_owned(),
                    arguments: [0x8000_0000, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x8000_0000,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "cmp-immediate-add-64",
            code: &[
                0xb100_041f, // adds xzr, x0, #1
                0x5400_0042, // b.hs +8
                0xd65f_03c0, // ret
                0x9100_0800, // add x0, x0, #2
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "wide add carries out".to_owned(),
                    arguments: [u64::MAX, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 1,
                    result_register: 0,
                },
                FixtureCase {
                    label: "wide add stays inside the word".to_owned(),
                    arguments: [0x8000_0000_0000_0000, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x8000_0000_0000_0000,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "adrp-page",
            code: &[
                0xb000_0001, // adrp x1, #0x1000
                0xd000_0000, // adrp x0, #0x2000
                0x8b01_0000, // add x0, x0, x1
                0xd65f_03c0, // ret
            ],
            cases: vec![FixtureCase {
                label: "page of the instruction address plus the page offset".to_owned(),
                arguments: [0, 0, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: 0x5000,
                result_register: 0,
            }],
        },
        Fixture {
            name: "adrp-negative",
            code: &[
                0xf0ff_ffe0, // adrp x0, #-0x1000
                0xd65f_03c0, // ret
            ],
            cases: vec![FixtureCase {
                label: "negative page offset".to_owned(),
                arguments: [0, 0, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: 0,
                result_register: 0,
            }],
        },
        Fixture {
            name: "subs-flags",
            code: &[
                0xeb01_0002, // subs x2, x0, x1
                0xaa02_03e0, // mov x0, x2
                0xd65f_03c0, // ret
            ],
            cases: vec![FixtureCase {
                label: "borrow sets N and clears C".to_owned(),
                arguments: [3, 5, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: 0xffff_ffff_ffff_fffe,
                result_register: 0,
            }],
        },
        Fixture {
            name: "adds-carry",
            code: &[
                0xab01_0002, // adds x2, x0, x1
                0xaa02_03e0, // mov x0, x2
                0xd65f_03c0, // ret
            ],
            cases: vec![FixtureCase {
                label: "carry out sets C and wraps to one".to_owned(),
                arguments: [u64::MAX, 2, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: 1,
                result_register: 0,
            }],
        },
        Fixture {
            name: "movn-immediate",
            code: &[
                0x1280_0e61, // mov w1, #-116 (MOVN w1, #0x73)
                0x2a01_03e0, // mov w0, w1
                0xd65f_03c0, // ret
            ],
            cases: vec![FixtureCase {
                label: "the inverted field fills the low word".to_owned(),
                arguments: [0, 0, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: 0xffff_ff8c,
                result_register: 0,
            }],
        },
        Fixture {
            name: "movn-immediate-64",
            code: &[
                0x9280_0e61, // movn x1, #0x73
                0xaa01_03e0, // mov x0, x1
                0xd65f_03c0, // ret
            ],
            cases: vec![FixtureCase {
                label: "the inversion reaches bit 63".to_owned(),
                arguments: [0, 0, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: 0xffff_ffff_ffff_ff8c,
                result_register: 0,
            }],
        },
        Fixture {
            name: "read-system-register",
            code: &[
                0xd53b_0023, // mrs x3, CTR_EL0
                0xd53b_00e4, // mrs x4, DCZID_EL0
                0x8b04_0060, // add x0, x3, x4
                0xd65f_03c0, // ret
            ],
            cases: vec![FixtureCase {
                label: "the cache registers read as constants".to_owned(),
                arguments: [0, 0, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                // `CTR_EL0 + DCZID_EL0`. The expected sum moved from
                // 0x8444_c014 to 0x8444_c008 because the engine now executes
                // `DC ZVA`: `DCZID_EL0` used to read 0x10, `DZ` set, which told
                // the guest the instruction was prohibited, and now reads 0x04 -
                // `DZ` clear so the instruction is allowed, and `BS` 4, meaning a
                // block of 4 << 4 words, which is the 64 bytes in
                // `CACHE_LINE_BYTES` that `CTR_EL0` reports as `DminLine`. The
                // value stays a literal on purpose: a fixture that read it from
                // the implementation would not catch the implementation drifting.
                expected: 0x8444_c008,
                result_register: 0,
            }],
        },
        Fixture {
            name: "read-system-register-zero",
            code: &[
                0xd53b_d041, // mrs x1, TPIDR_EL0
                0xd53b_4402, // mrs x2, FPCR
                0x8b02_0020, // add x0, x1, x2
                0xd65f_03c0, // ret
            ],
            cases: vec![FixtureCase {
                label: "the thread pointer and FPCR read as zero".to_owned(),
                arguments: [0, 0, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: 0,
                result_register: 0,
            }],
        },
        Fixture {
            name: "adds-immediate-32",
            code: &[
                0x3100_0402, // adds w2, w0, #1
                0x2a02_03e0, // mov w0, w2
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "carry out wraps the low word to zero".to_owned(),
                    arguments: [0xffff_ffff, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0,
                    result_register: 0,
                },
                FixtureCase {
                    label: "no carry keeps the sum".to_owned(),
                    arguments: [5, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 6,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "subs-immediate-32",
            code: &[
                0x7100_0402, // subs w2, w0, #1
                0x2a02_03e0, // mov w0, w2
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "borrow under zero stays in the low word".to_owned(),
                    arguments: [0, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0xffff_ffff,
                    result_register: 0,
                },
                FixtureCase {
                    label: "the high half of the argument is ignored".to_owned(),
                    arguments: [0x1_0000_0005, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 4,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "and-immediate-32",
            code: &[
                0x1214_0c00, // and w0, w0, #0xf000
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "all ones keeps only the mask, zero-extended".to_owned(),
                    arguments: [u64::MAX, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0xf000,
                    result_register: 0,
                },
                FixtureCase {
                    label: "one nibble out of the low word".to_owned(),
                    arguments: [0x1234_5678, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x5000,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "logical-immediate-64",
            code: &[
                0x9240_1c02, // and x2, x0, #0xff
                0xaa02_03e0, // mov x0, x2
                0xd65f_03c0, // ret
            ],
            cases: vec![FixtureCase {
                label: "keeps the low byte only".to_owned(),
                arguments: [0x1234_5678_9abc_def0, 0, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: 0xf0,
                result_register: 0,
            }],
        },
        Fixture {
            name: "orr-eor-immediate",
            code: &[
                0xb240_0002, // orr x2, x0, #1
                0xd240_3c42, // eor x2, x2, #0xffff
                0xaa02_03e0, // mov x0, x2
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "set one bit then flip the low halfword".to_owned(),
                    arguments: [0x1000, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0xeffe,
                    result_register: 0,
                },
                FixtureCase {
                    label: "the high half of the register survives".to_owned(),
                    arguments: [0xffff_ffff_ffff_0000, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0xffff_ffff_ffff_fffe,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "logical-shifted-32",
            code: &[
                0x0a02_1020, // and w0, w1, w2, lsl #4
                0x2a01_0003, // orr w3, w0, w1
                0x4a42_2060, // eor w0, w3, w2, lsr #8
                0x4b81_0400, // sub w0, w0, w1, asr #1
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "small operands".to_owned(),
                    arguments: [0, 3, 1, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 2,
                    result_register: 0,
                },
                FixtureCase {
                    label: "all ones stays in the low word".to_owned(),
                    arguments: [0, 0xffff_ffff, 0xffff_ffff, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0xff00_0001,
                    result_register: 0,
                },
                FixtureCase {
                    label: "ignores the high words of the arguments".to_owned(),
                    arguments: [0, 0x1_0000_0005, 0x2_0000_0002, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 3,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "add-sub-shifted-32",
            code: &[
                0x0b02_0820, // add w0, w1, w2, lsl #2
                0x6b41_041f, // cmp w0, w1, lsr #1
                0x5400_004a, // b.ge +0x8
                0x5100_0400, // sub w0, w0, #1
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "signed less subtracts".to_owned(),
                    arguments: [0, 0xffff_ffff, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0xffff_fffe,
                    result_register: 0,
                },
                FixtureCase {
                    label: "signed greater skips the subtract".to_owned(),
                    arguments: [0, 4, 1, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 8,
                    result_register: 0,
                },
                FixtureCase {
                    label: "high words ignored".to_owned(),
                    arguments: [0, 0x7_0000_0002, 0x9_0000_0003, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 14,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "fibonacci",
            code: FIBONACCI,
            cases: [0u64, 1, 2, 5, 10, 20, 50]
                .into_iter()
                .map(|n| FixtureCase {
                    label: format!("n={n}"),
                    arguments: [n, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: reference_fibonacci(n),
                    result_register: 0,
                })
                .collect(),
        },
        Fixture {
            name: "array-sum",
            code: ARRAY_SUM,
            cases: [
                &[][..],
                &[42][..],
                &[1, 2, 3, 4][..],
                &[u64::MAX, 1, 0][..],
                &[u64::MAX, u64::MAX][..],
            ]
            .into_iter()
            .map(array_sum_case)
            .chain(std::iter::once(array_sum_case(
                &(0..256).map(|index| index * 3).collect::<Vec<_>>(),
            )))
            .collect(),
        },
        Fixture {
            name: "hash-mix",
            code: HASH_MIX,
            cases: [0u64, 1, 42, 0xdead_beef, u64::MAX]
                .into_iter()
                .map(|value| FixtureCase {
                    label: format!("value={value:#x}"),
                    arguments: [value, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: reference_hash_mix(value),
                    result_register: 0,
                })
                .collect(),
        },
        Fixture {
            name: "stack-frame",
            code: STACK_FRAME,
            cases: vec![FixtureCase {
                label: "no arguments".to_owned(),
                arguments: [0; 6],
                memory: GuestMemory::new().unwrap(),
                expected: 42,
                result_register: 0,
            }],
        },
        Fixture {
            name: "nested-call",
            code: NESTED_CALL,
            cases: vec![FixtureCase {
                label: "no arguments".to_owned(),
                arguments: [0; 6],
                memory: GuestMemory::new().unwrap(),
                expected: 123,
                result_register: 0,
            }],
        },
        Fixture {
            name: "memory-copy",
            code: MEMORY_COPY,
            cases: vec![memory_copy_case()],
        },
        Fixture {
            name: "bit-branches",
            code: BIT_BRANCHES,
            cases: [0u64, 8, 1 << 63, (1 << 63) | 8, u64::MAX]
                .into_iter()
                .map(|value| FixtureCase {
                    label: format!("value={value:#x}"),
                    arguments: [value, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: reference_bit_branches(value),
                    result_register: 0,
                })
                .collect(),
        },
        Fixture {
            name: "compare-immediate",
            code: COMPARE_IMMEDIATE,
            cases: [0u64, 4, 5, 6, 10, i64::MAX as u64, u64::MAX]
                .into_iter()
                .map(|value| FixtureCase {
                    label: format!("value={value}"),
                    arguments: [value, 0, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: reference_compare_immediate(value),
                    result_register: 0,
                })
                .collect(),
        },
        Fixture {
            name: "condition-matrix",
            code: CONDITION_MATRIX,
            cases: [
                (5u64, 5u64),
                (5, 6),
                (6, 5),
                ((-2i64) as u64, 1),
                (i64::MIN as u64, 1),
                (u64::MAX, 0),
            ]
            .into_iter()
            .map(|(left, right)| FixtureCase {
                label: format!("{left:#x} vs {right:#x}"),
                arguments: [left, right, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: reference_condition_matrix(left, right),
                result_register: 0,
            })
            .collect(),
        },
        Fixture {
            name: "wide-move-32",
            code: WIDE_MOVE_32_SEQUENCE,
            cases: vec![FixtureCase {
                label: "32-bit wide moves zero-extend and movk keeps the lane".to_owned(),
                arguments: [0, 0, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: 0x1_00aa_00ff,
                result_register: 0,
            }],
        },
        Fixture {
            name: "cbz-w32",
            code: &[
                0x3400_0041, // branch on the low word only
                0xd280_00e1, // movz x1, #7
                0xd280_0002, // movz x2, #0
                0xaa01_03e0, // mov x0, x1
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "cbz w1 branches when only the upper word is set".to_owned(),
                    arguments: [0, 0x1_0000_0000, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 0x1_0000_0000,
                    result_register: 0,
                },
                FixtureCase {
                    label: "cbz w1 falls through when the low word is set".to_owned(),
                    arguments: [0, 1, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 7,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "cbnz-w32",
            code: &[
                0x3500_0041, // branch on the low word only
                0xd280_00e1, // movz x1, #7
                0xd280_0002, // movz x2, #0
                0xaa01_03e0, // mov x0, x1
                0xd65f_03c0, // ret
            ],
            cases: vec![
                FixtureCase {
                    label: "cbnz w1 falls through when only the upper word is set".to_owned(),
                    arguments: [0, 0x1_0000_0000, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 7,
                    result_register: 0,
                },
                FixtureCase {
                    label: "cbnz w1 branches when the low word is set".to_owned(),
                    arguments: [0, 1, 0, 0, 0, 0],
                    memory: GuestMemory::new().unwrap(),
                    expected: 1,
                    result_register: 0,
                },
            ],
        },
        Fixture {
            name: "hints",
            code: HINT_SEQUENCE,
            cases: vec![FixtureCase {
                label: "hints and bti retire without changing state".to_owned(),
                arguments: [7, 0, 0, 0, 0, 0],
                memory: GuestMemory::new().unwrap(),
                expected: 8,
                result_register: 0,
            }],
        },
        Fixture {
            name: "sum-six",
            code: SUM_SIX,
            cases: vec![FixtureCase {
                label: "1+2+3+4+5+6".to_owned(),
                arguments: [1, 2, 3, 4, 5, 6],
                memory: GuestMemory::new().unwrap(),
                expected: 21,
                result_register: 0,
            }],
        },
    ])
}

/// A fixture whose body reaches its callee through a register: a PLT-shaped stub
/// loads a GOT slot, calls through the register it loaded, and returns into a
/// continuation that keeps working with what the callee left behind.
///
/// It is a separate list from [`fixtures`] because it needs more than one body.
/// The stub names no callee: the only thing that says where the call goes is the
/// slot the loader bound, and that binding exists twice - in guest memory, where
/// the interpreter reads it, and in the code map, where the translator reads it.
/// The fixture is worth having because those two records of the same binding have
/// to agree, and because the state comparison is what catches it when they do not.
///
/// The bodies are the shape the engine has now: the call is the last word of its
/// body, the instruction after it starts a body of its own, and the callee is a
/// third. The interpreter's per-block model returns to a body start, so a stub
/// that kept working inside the body it called from would be a return address it
/// refuses - the fixture would then measure the refusal rather than the call.
struct MappedFixture {
    name: &'static str,
    /// The image the interpreter executes, contiguous from [`GUEST_ADDRESS`].
    image: &'static [u32],
    /// The addresses that start a body: the entry, the continuation after the
    /// call, and the callee.
    bodies: &'static [u64],
    /// The GOT slot the stub loads.
    slot: u64,
    /// The address the loader bound in that slot.
    bound: u64,
    cases: Vec<FixtureCase>,
}

impl MappedFixture {
    /// The words of the body starting at `address`, up to the next body.
    fn body(&self, address: u64) -> Vec<u8> {
        let start = usize::try_from((address - GUEST_ADDRESS) / 4).unwrap();
        let end = self
            .bodies
            .iter()
            .copied()
            .filter(|candidate| *candidate > address)
            .min()
            .map_or(self.image.len(), |next| {
                usize::try_from((next - GUEST_ADDRESS) / 4).unwrap()
            });
        instruction_bytes(&self.image[start..end])
    }

    /// The image the interpreter would see if the three bodies were one: kept for
    /// the oracle dump and for naming a rejected instruction's word.
    fn image(&self) -> Vec<u8> {
        instruction_bytes(self.image)
    }

    /// The bodies as `(address, code)` pairs, in address order.
    fn body_codes(&self) -> Vec<(u64, Vec<u8>)> {
        self.bodies
            .iter()
            .map(|address| (*address, self.body(*address)))
            .collect()
    }

    /// The map the translator reads the binding from: one body per address, and
    /// the slot pointing at the callee.
    fn code_map(&self) -> CodeMap {
        let mut map = CodeMap::new();
        for address in self.bodies {
            map.insert(*address, self.body(*address))
                .unwrap_or_else(|error| panic!("{}: body {address:#x}: {error}", self.name));
        }
        map.insert_slot(self.slot, self.bound);
        map
    }
}

const INDIRECT_ENTRY: u64 = GUEST_ADDRESS;
const INDIRECT_CALLEE_ADDRESS: u64 = GUEST_ADDRESS + 0x10;

/// The GOT slot the stub loads, in a page of its own so a stray write to it
/// shows up in the memory comparison rather than inside the code image.
const INDIRECT_SLOT: u64 = 0x3018;

/// The image the interpreter would see if the two bodies were one, contiguous
/// and in address order, with no data in the middle of it.
///
/// Read the words against the addresses: the body is at `0x1000`, so
/// `adrp x16, #0x2000` names the page at `0x3000`, and the `add` takes `X16` to
/// `0x3018`, the slot the loader bound. The `br` at `0x100c` is the last word of
/// the first body and reaches the callee at `0x1010`, which leaves `X2`, `X3` and
/// the flags defined before it returns.
///
/// The branch is `BR` and not `BLR`: the callee's result is this body's result, so
/// nothing comes back to the stub. That is the shape the indirect path has today.
/// A call that comes back needs the callee to return into the caller's
/// continuation, and a dispatched callee's `RET` names an address the block it was
/// lowered in cannot resolve, so it faults; that is #188's shape and it is not
/// what this fixture pins.
///
/// Each comment is the instruction and nothing else, because the encoding oracle
/// assembles it and compares it with the word.
const INDIRECT_IMAGE: &[u32] = &[
    0xd000_0010, // adrp x16, #0x2000
    0x9100_6210, // add x16, x16, #0x18
    0xf940_0211, // ldr x17, [x16]
    0xd61f_0220, // br x17
    0xb100_1c22, // adds x2, x1, #7
    0xca02_0063, // eor x3, x3, x2
    0x8b02_0000, // add x0, x0, x2
    0xd65f_03c0, // ret
];

const INDIRECT_BODIES: &[u64] = &[INDIRECT_ENTRY, INDIRECT_CALLEE_ADDRESS];

/// Guest memory with the slot page mapped and the callee's address bound in it,
/// which is the only thing that tells the interpreter where the call goes.
fn indirect_slot_memory(bound: u64) -> GuestMemory {
    let mut memory = GuestMemory::new().unwrap();
    let mut page = vec![0u8; 0x100];
    page[0x18..0x20].copy_from_slice(&bound.to_le_bytes());
    memory.map_region(0x3000, page).unwrap();
    memory
}

/// A slot-reached callee that *returns* into its caller's continuation.
///
/// `BLR` overwrites `X30` with its own return address, so a caller that means to
/// return itself keeps the old one in `X19`; the continuation restores it and
/// returns. The call therefore leaves the body and comes back, which is the shape
/// #188's dispatcher loop makes possible: the callee's `RET` names an address in
/// the caller's continuation body, and the loop re-enters the caller there.
const RETURNING_IMAGE: &[u32] = &[
    0xaa1e_03f3, // 0x1000: mov x19, x30
    0xd000_0010, // 0x1004: adrp x16, #0x2000
    0x9100_6210, // 0x1008: add x16, x16, #0x18
    0xf940_0211, // 0x100c: ldr x17, [x16]
    0xd63f_0220, // 0x1010: blr x17
    0x8b02_0000, // 0x1014: add x0, x0, x2
    0xaa13_03fe, // 0x1018: mov x30, x19
    0xd65f_03c0, // 0x101c: ret
    0xb100_1c22, // 0x1020: adds x2, x1, #7
    0xca02_0063, // 0x1024: eor x3, x3, x2
    0xd65f_03c0, // 0x1028: ret
];

const RETURNING_BODIES: &[u64] = &[GUEST_ADDRESS, GUEST_ADDRESS + 0x14, GUEST_ADDRESS + 0x20];

fn mapped_fixtures() -> Vec<MappedFixture> {
    let cases = [
        ("x0=5 x1=9", [5u64, 9, 0, 0, 0, 0], 21u64),
        ("x0=0 x1=0", [0u64, 0, 0, 0, 0, 0], 7u64),
        ("x0=100 x1=1", [100u64, 1, 0, 0, 0, 0], 108u64),
    ]
    .into_iter()
    .map(|(label, arguments, expected)| FixtureCase {
        label: label.to_owned(),
        arguments,
        memory: indirect_slot_memory(INDIRECT_CALLEE_ADDRESS),
        expected,
        result_register: 0,
    })
    .collect();
    let returning = [
        ("x0=5 x1=9", [5u64, 9, 0, 0, 0, 0], 21u64),
        ("x0=0 x1=0", [0u64, 0, 0, 0, 0, 0], 7u64),
        ("x0=100 x1=1", [100u64, 1, 0, 0, 0, 0], 108u64),
    ]
    .into_iter()
    .map(|(label, arguments, expected)| FixtureCase {
        label: label.to_owned(),
        arguments,
        memory: indirect_slot_memory(GUEST_ADDRESS + 0x20),
        expected,
        result_register: 0,
    })
    .collect();
    Vec::from([
        MappedFixture {
            name: "indirect-call-through-a-slot",
            image: INDIRECT_IMAGE,
            bodies: INDIRECT_BODIES,
            slot: INDIRECT_SLOT,
            bound: INDIRECT_CALLEE_ADDRESS,
            cases,
        },
        MappedFixture {
            name: "indirect-call-that-returns",
            image: RETURNING_IMAGE,
            bodies: RETURNING_BODIES,
            slot: INDIRECT_SLOT,
            bound: GUEST_ADDRESS + 0x20,
            cases: returning,
        },
    ])
}

fn extract_edges_case(a: u64, b: u64, c: u64) -> FixtureCase {
    FixtureCase {
        label: format!("a={a:#x} b={b:#x} c={c:#x}"),
        arguments: [a, b, c, 0, 0, 0],
        memory: GuestMemory::new().unwrap(),
        expected: reference_extract_edges(a, b, c),
        result_register: 0,
    }
}

fn reference_extract_edges(a: u64, b: u64, c: u64) -> u64 {
    // `extr x6, x0, x1, #0` answers Xm, which is x1, and `extr x7, x0, x1, #63`
    // answers (Xm >> 63) | (Xn << 1) = (x1 >> 63) | (x0 << 1). Both lines here
    // used to name the halves the other way round, matching the bug.
    let moved = b;
    let top = (b >> 63) | (a << 1);
    let rotated = c.rotate_right(17);
    moved ^ top ^ rotated
}

fn multiply_mix_case(a: u64, b: u64, c: u64, d: u64, e: u64) -> FixtureCase {
    FixtureCase {
        label: format!("a={a:#x} b={b:#x} c={c:#x} d={d:#x} e={e:#x}"),
        arguments: [a, b, c, d, e, 0],
        memory: GuestMemory::new().unwrap(),
        expected: reference_multiply_mix(a, b, c, d, e),
        result_register: 0,
    }
}

fn array_sum_case(values: &[u64]) -> FixtureCase {
    let mut memory = GuestMemory::new().unwrap();
    if !values.is_empty() {
        let bytes = values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        memory.map_region(ARRAY_ADDRESS, bytes).unwrap();
    }
    FixtureCase {
        label: format!("{values:?}"),
        arguments: [ARRAY_ADDRESS, values.len() as u64, 0, 0, 0, 0],
        memory,
        expected: reference_array_sum(values),
        result_register: 0,
    }
}

fn memory_copy_case() -> FixtureCase {
    let mut memory = GuestMemory::new().unwrap();
    memory.map_zeroed(ARRAY_ADDRESS, 24).unwrap();
    memory.write_u64(ARRAY_ADDRESS + 8, 0xfeed_beef).unwrap();
    FixtureCase {
        label: "copy 0xfeedbeef".to_owned(),
        arguments: [0, ARRAY_ADDRESS, 0, 0, 0, 0],
        memory,
        expected: 0xfeed_beef,
        result_register: 0,
    }
}

fn reference_fibonacci(n: u64) -> u64 {
    let (mut current, mut next) = (0u64, 1u64);
    for _ in 0..n {
        (current, next) = (next, current.wrapping_add(next));
    }
    current
}

fn reference_multiply_mix(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64 {
    let mul = a.wrapping_mul(b);
    let madd = c.wrapping_mul(d).wrapping_add(e);
    let msub = e.wrapping_sub(a.wrapping_mul(c));
    let umulh = ((u128::from(a) * u128::from(b)) >> 64) as u64;
    // `extr x10, x0, x1, #8`: Xn = x0 is the high half and Xm = x1 the low
    // half, so the result is (x1 >> 8) | (x0 << 56). This reference had the two
    // exchanged, in the same direction as the lowering it was checking, which
    // is why the two agreed with each other and with nothing else.
    let extr = (b >> 8) | (a << 56);
    mul ^ madd ^ msub ^ umulh ^ extr
}

fn reference_array_sum(values: &[u64]) -> u64 {
    values
        .iter()
        .fold(0u64, |sum, value| sum.wrapping_add(*value))
}

fn reference_hash_mix(value: u64) -> u64 {
    let mut value = value ^ 0x9e37;
    value = value.wrapping_shl(13);
    value ^= 0x7feb;
    value = value.wrapping_shr(7);
    value & 0xff
}

fn reference_bit_branches(value: u64) -> u64 {
    let mut result = if value & (1 << 3) == 0 { 0 } else { 1 };
    if value & (1 << 63) == 0 {
        result += 2;
    }
    result
}

fn reference_compare_immediate(value: u64) -> u64 {
    if (value as i64) < 5 {
        1
    } else if value == 5 {
        0
    } else {
        2
    }
}

fn reference_condition_matrix(left: u64, right: u64) -> u64 {
    let result = left.wrapping_sub(right);
    let sign = 1u64 << 63;
    let n = result & sign != 0;
    let z = result == 0;
    let c = left >= right;
    let v = (left ^ right) & (left ^ result) & sign != 0;
    let mut mask = 0;
    if z {
        mask |= 1;
    }
    if !z {
        mask |= 2;
    }
    if c {
        mask |= 4;
    }
    if !c {
        mask |= 8;
    }
    if n != v {
        mask |= 16;
    }
    if z || n != v {
        mask |= 32;
    }
    if !z && n == v {
        mask |= 64;
    }
    if n == v {
        mask |= 128;
    }
    if n {
        mask |= 256;
    }
    if !n {
        mask |= 512;
    }
    if v {
        mask |= 1024;
    }
    if !v {
        mask |= 2048;
    }
    if c && !z {
        mask |= 4096;
    }
    if !c || z {
        mask |= 8192;
    }
    // B.cond with condition 1111 (NV) is always taken on A64.
    mask |= 16384;
    mask
}

fn instruction_bytes(code: &[u32]) -> Vec<u8> {
    code.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn interpreter_run(backend: &InterpreterBackend, code: &[u8], case: &FixtureCase) -> ObservedRun {
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .unwrap_or_else(|error| panic!("InterpreterBackend rejected {}: {error}", case.label));
    let plan = block.execution_plan().unwrap_or_else(|| {
        panic!(
            "InterpreterBackend is missing an execution plan for {}",
            case.label
        )
    });
    assert!(
        block.code().is_none(),
        "InterpreterBackend returned native code instead of a plan for {}",
        case.label
    );
    let mut memory = case.memory.clone();
    let state = plan
        .execute_with_state(case.arguments, &mut memory, MAX_STEPS)
        .unwrap_or_else(|error| panic!("interpreter failed on {}: {error}", case.label));
    ObservedRun { state, memory }
}

fn translator_run(
    backend: &TranslatorBackend,
    code: &[u8],
    case: &FixtureCase,
    options: Options,
) -> Result<ObservedRun, TranslationError> {
    let block = backend.translate_with_options(
        &TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        },
        options,
    )?;
    let machine_code = block.code().unwrap_or_else(|| {
        panic!(
            "TranslatorBackend is missing x86_64 code for {}",
            case.label
        )
    });
    assert!(
        block.execution_plan().is_none(),
        "TranslatorBackend fell back to an interpreted plan for {}",
        case.label
    );
    let executable = ExecutableCode::from_code(machine_code).unwrap_or_else(|error| {
        panic!("failed to seal translated code for {}: {error}", case.label)
    });

    // The block reads and writes the whole guest state through this context, so
    // the harness sees exactly what the interpreter reports: every general
    // purpose register, the stack pointer, the flags and the memory image the
    // block left behind.
    let mut memory = case.memory.clone();
    let mut context = GuestContext::entered_at(GUEST_ADDRESS);
    context.registers = [0u64; 31];
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;

    let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
        // SAFETY: `translate` emits a block that follows this signature and keeps
        // every guest value inside its own frame.
        std::mem::transmute(executable.as_ptr())
    };
    let result = entry(
        case.arguments[0],
        case.arguments[1],
        case.arguments[2],
        case.arguments[3],
        case.arguments[4],
        case.arguments[5],
        &mut context,
    );

    assert_eq!(
        context.fault, 0,
        "{}: the translated block reported a fault from a helper it called",
        case.label
    );
    assert_eq!(
        context.flags & !0xff,
        0,
        "{}: the translated block left bits outside the NZCV byte set",
        case.label
    );
    let flags = Nzcv {
        n: context.flags & 0x8 != 0,
        z: context.flags & 0x4 != 0,
        c: context.flags & 0x2 != 0,
        v: context.flags & 0x1 != 0,
    };

    Ok(ObservedRun {
        state: ExecutionState {
            result,
            registers: context.registers,
            sp: context.sp,
            flags,
        },
        memory,
    })
}

/// The oracle for a fixture whose bodies call each other.
///
/// The interpreter plans a *unit*: bodies that share one register file and one
/// step budget, with a call's return address resolved against every body. That
/// is the shape the translator's map has, so the two are compared as the same
/// program rather than as a body and a stack of special cases.
fn interpreter_run_unit(
    backend: &InterpreterBackend,
    fixture: &MappedFixture,
    case: &FixtureCase,
) -> ObservedRun {
    let owned = fixture.body_codes();
    let bodies: Vec<UnitBody<'_>> = owned
        .iter()
        .map(|(address, code)| UnitBody {
            address: *address,
            code,
        })
        .collect();
    let unit = TranslationUnit::new(&bodies, GUEST_ADDRESS);
    let block = backend
        .translate_unit(&unit)
        .unwrap_or_else(|error| panic!("interpreter rejected {}: {error}", case.label));
    let plan = block.execution_plan().unwrap_or_else(|| {
        panic!(
            "interpreter is missing an execution plan for {}",
            case.label
        )
    });
    let mut memory = case.memory.clone();
    // The chain hands a body the host frame in X30, and a fixture that copies
    // X30 into another register carries it: the oracle starts from the same
    // entry state or the comparison is about the entry, not about the code.
    let mut entry = translation_core::interpreter::GuestState {
        registers: [0u64; 31],
        sp: memory.stack_pointer(),
        flags: Nzcv::default(),
    };
    entry.registers[..case.arguments.len()].copy_from_slice(&case.arguments);
    entry.registers[30] = translation_core::HOST_FRAME;
    let state = plan
        .execute_from_state(&entry, &mut memory, MAX_STEPS)
        .unwrap_or_else(|error| panic!("interpreter failed on {}: {error}", case.label));
    ObservedRun { state, memory }
}

/// The same comparison, through the shape an indirect call has to be run in: a
/// map carrying both bodies and the slot the stub loads, and a runtime that
/// dispatches the call the stub makes.
///
/// The binding exists twice in this shape - in guest memory for the interpreter
/// and in the map for the translator - and neither is derived from the other
/// here. A case whose two records disagree fails in the comparison below rather
/// than being papered over.
fn translator_run_through_map(
    map: &CodeMap,
    case: &FixtureCase,
    options: Options,
) -> Result<ObservedRun, TranslationError> {
    let runtime = TranslationRuntime::with_options(map.clone(), options);
    let mut memory = case.memory.clone();
    // The guest arguments arrive in X0..=X5, which is where the entry contract
    // puts them for a block entered from the host. A dispatched call does not
    // take arguments from the host, so they are seeded here and the block reads
    // them out of the context like any other register.
    let mut registers = [0u64; 31];
    registers[..case.arguments.len()].copy_from_slice(&case.arguments);
    let mut context = GuestContext::entered_at(0);
    context.registers = registers;
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let result = runtime
        .call(GUEST_ADDRESS, &mut context)
        .expect("the chain returns a result");
    if let Some(refusal) = runtime.refusal() {
        return Err(refusal);
    }
    // The return value is the failure channel now: the `call` above returned
    // `Ok`, so the run did not fault. `context.fault` stays the block's own
    // record of what it hit, which is why it is not read for the verdict here.
    assert_eq!(
        context.flags & !0xff,
        0,
        "{}: the translated block left bits outside the NZCV byte set",
        case.label
    );
    let flags = Nzcv {
        n: context.flags & 0x8 != 0,
        z: context.flags & 0x4 != 0,
        c: context.flags & 0x2 != 0,
        v: context.flags & 0x1 != 0,
    };
    Ok(ObservedRun {
        state: ExecutionState {
            result,
            registers: context.registers,
            sp: context.sp,
            flags,
        },
        memory,
    })
}

/// Everything a fixture can leave behind in memory: the low regions the
/// fixtures map and the frame around the stack pointer.
fn memory_image(memory: &GuestMemory) -> Vec<Option<u64>> {
    let sp = memory.stack_pointer();
    (0..0x4000u64)
        .step_by(8)
        .chain((sp.saturating_sub(0x1000)..sp + 0x1000).step_by(8))
        .map(|address| memory.read_width(address, 8).ok())
        .collect()
}

/// Run one case through the translated backend, optionally watching a register.
///
/// The run goes through `TranslationRuntime` rather than the sealed block the
/// differential comparison uses, because a watch is a property of the runtime:
/// it decides what the translator emits. Both paths run the same translated
/// code, so a difference here would be a difference in the emission.
fn translator_run_watching(
    code: &[u8],
    case: &FixtureCase,
    register: Option<u8>,
) -> (ObservedRun, usize) {
    let mut memory = case.memory.clone();
    let mut registers = [0u64; 31];
    registers[..case.arguments.len()].copy_from_slice(&case.arguments);
    let mut context = GuestContext::entered_at(0);
    context.registers = registers;
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let mut map = CodeMap::new();
    map.insert(GUEST_ADDRESS, code.to_vec())
        .expect("the fixture");
    let mut runtime = TranslationRuntime::new(map);
    runtime.watch_register(register);
    let result = runtime
        .call(GUEST_ADDRESS, &mut context)
        .expect("the chain returns a result");
    // The return value is the failure channel now: the `call` above returned
    // `Ok`, so the run did not fault. `context.fault` stays the block's own
    // record of what it hit, which is why it is not read for the verdict here.
    let flags = Nzcv {
        n: context.flags & 0x8 != 0,
        z: context.flags & 0x4 != 0,
        c: context.flags & 0x2 != 0,
        v: context.flags & 0x1 != 0,
    };
    let recorded = memory.register_history().len();
    (
        ObservedRun {
            state: ExecutionState {
                result,
                registers: context.registers,
                sp: context.sp,
                flags,
            },
            memory,
        },
        recorded,
    )
}

#[test]
fn a_watch_on_any_register_leaves_every_fixture_case_unchanged() {
    // The ring is an instrument: it records and changes nothing. The proof is
    // that every fixture case ends in the same guest state and the same memory
    // image whether a register is watched or not, for every register in turn.
    let mut compared = 0;
    let mut recorded = 0;
    for fixture in fixtures() {
        let code = instruction_bytes(fixture.code);
        for case in &fixture.cases {
            let (plain, _) = translator_run_watching(&code, case, None);
            for register in 0..31u8 {
                let (watched, writes) = translator_run_watching(&code, case, Some(register));
                recorded += writes;
                assert_eq!(
                    plain.state, watched.state,
                    "{}: watching x{register} changed the final state",
                    case.label
                );
                assert_eq!(
                    memory_image(&plain.memory),
                    memory_image(&watched.memory),
                    "{}: watching x{register} changed the memory image",
                    case.label
                );
                compared += 1;
            }
        }
    }
    assert!(
        compared > 0,
        "the inertness check compared no fixture cases at all"
    );
    assert!(
        recorded > 0,
        "no watched run recorded a single write, so the instrument was never on"
    );
}

/// Every fixture case, through the interpreter and through the translator
/// emitted with `options`. The shape changes the bytes and nothing the block
/// promises, so the same comparison has to hold for both of them.
fn compare_every_fixture_case(options: Options) {
    let interpreter = InterpreterBackend::new();
    let translator = TranslatorBackend::new();
    assert_eq!(interpreter.name(), "reference-interpreter");
    assert_eq!(translator.name(), "reference-translator");

    let mut tally = Tally::default();
    for fixture in fixtures() {
        let code = instruction_bytes(fixture.code);
        for case in &fixture.cases {
            let expected = interpreter_run(&interpreter, &code, case);
            let translated = translator_run(&translator, &code, case, options);
            compare_case(
                fixture.name,
                case,
                &expected,
                translated,
                &code,
                false,
                &mut tally,
            );
        }
    }
    // The same comparison for the fixtures whose body reaches its callee through
    // a register. They run here, inside the suite's own loop, so the shape is
    // guarded on every pull request by the comparison that already covers the
    // single-body fixtures, including the registers, the flags and the memory
    // image and not only the return value.
    for fixture in mapped_fixtures() {
        let map = fixture.code_map();
        for case in &fixture.cases {
            let expected = interpreter_run_unit(&interpreter, &fixture, case);
            let translated = translator_run_through_map(&map, case, options);
            // The rejection check reads a single code image, and this fixture has
            // three bodies; the address it would name is inside one of them.
            let image = fixture.image();
            compare_case(
                fixture.name,
                case,
                &expected,
                translated,
                &image,
                true,
                &mut tally,
            );
        }
    }

    assert!(
        tally.compared > 0,
        "no fixture case exercised translated code; the translator path is missing"
    );
    // v0.9 lowered the variable shifts, which were the last instructions
    // the decoder could produce that this translator refused, so nothing in
    // the fixture list is rejected any more. The counter stays asserted in
    // the other direction: a future fixture the translator refuses fails here
    // rather than being skipped, and whoever added it has to either lower it or
    // record in writing why the decoder produces something the translator
    // cannot, since today no such instruction exists.
    assert_eq!(
        tally.rejected, 0,
        "no fixture may be rejected by the translator; one that is needs a decision, not a silent skip"
    );
    assert!(
        tally.failures.is_empty(),
        "{} fixture case failure(s):\n{}",
        tally.failures.len(),
        tally.failures.join("\n")
    );
    eprintln!(
        "differential: {} translated case comparisons, {} explicit UnsupportedInstruction rejections, shared_epilogue={}",
        tally.compared, tally.rejected, options.shared_epilogue
    );
}

/// What a suite run has counted so far.
#[derive(Default)]
struct Tally {
    compared: usize,
    rejected: usize,
    failures: Vec<String>,
}

/// One fixture case: what the oracle says, against what the translator produced.
///
/// Every field the contract calls live at the exit the fixture takes is compared
/// here, for both fixture shapes: the return value, the whole register file, the
/// stack pointer, the flags and the final memory image.
fn compare_case(
    name: &str,
    case: &FixtureCase,
    expected: &ObservedRun,
    translated: Result<ObservedRun, TranslationError>,
    code: &[u8],
    through_a_chain: bool,
    tally: &mut Tally,
) {
    let slot = case.result_register as usize;
    if expected.state.registers[slot] != case.expected {
        tally.failures.push(format!(
            "{}/{}: interpreter result 0x{:x} != expected 0x{:x} (register x{slot})",
            name, case.label, expected.state.registers[slot], case.expected
        ));
    }
    if slot == 0 && expected.state.registers[0] != expected.state.result {
        tally.failures.push(format!(
            "{}/{}: return value must equal X0",
            name, case.label
        ));
    }

    match translated {
        Ok(translated) => {
            if translated.state.result != expected.state.result {
                tally.failures.push(format!(
                    "{}/{}: translated return value 0x{:x} != interpreter 0x{:x}",
                    name, case.label, translated.state.result, expected.state.result
                ));
            }
            // X30 is compared like every other register, but each side is held
            // to the value its own contract names rather than to the other
            // side's: a chain that returns through its root puts the host's own
            // X30 back, and the reference model leaves the value the body ended
            // on. Both are specific claims about this row - the host's value is
            // what the harness's context held before the call, and the frame is
            // what the body was handed - so a change to either is a failure, not
            // an exclusion.
            let registers_agree = translated.state.registers[..30]
                == expected.state.registers[..30]
                && translated.state.sp == expected.state.sp
                && translated.state.flags == expected.state.flags;
            if !registers_agree {
                tally.failures.push(format!(
                    "{}/{}: final guest state differs: translated {:?} != interpreter {:?}",
                    name, case.label, translated.state, expected.state
                ));
            }
            // X30 is compared like every other register, but each side is held to
            // the value its own contract names rather than to the other side's.
            // Through a chain the translated run restores the host's own X30,
            // which this harness entered with as 0, and the reference model ends
            // on the frame the body was handed. Without a chain both sides were
            // entered directly with 0 and both must still hold it. Either way it
            // is a claim about this row, so a lowering that puts the wrong value
            // in the link register fails here instead of being skipped.
            let (expected_translated, expected_interpreted) = if through_a_chain {
                (0, translation_core::HOST_FRAME)
            } else {
                (0, 0)
            };
            if translated.state.registers[30] != expected_translated {
                tally.failures.push(format!(
                    "{}/{}: translated X30 must be {expected_translated:#x} at this exit, \
                     not {:#x}",
                    name, case.label, translated.state.registers[30]
                ));
            }
            if expected.state.registers[30] != expected_interpreted {
                tally.failures.push(format!(
                    "{}/{}: the reference model's X30 must be {expected_interpreted:#x} at \
                     this exit, not {:#x}",
                    name, case.label, expected.state.registers[30]
                ));
            }
            if translated.memory != expected.memory {
                tally.failures.push(format!(
                    "{}/{}: final guest memory image differs",
                    name, case.label
                ));
            }
            tally.compared += 1;
        }
        Err(TranslationError::UnsupportedInstruction { word, offset }) => {
            assert_eq!(
                offset % 4,
                0,
                "{name} / {}: rejection offset {offset} is not instruction-aligned",
                case.label
            );
            let actual = code
                .get(offset..offset + 4)
                .and_then(|bytes| bytes.try_into().ok())
                .map(u32::from_le_bytes)
                .unwrap_or_else(|| {
                    panic!(
                        "{name} / {}: rejection offset {offset} is outside the function",
                        case.label
                    )
                });
            assert_eq!(
                actual, word,
                "{name} / {}: rejection must identify an instruction in the fixture",
                case.label
            );
            tally.rejected += 1;
        }
        Err(error) => tally.failures.push(format!(
            "{name} / {}: TranslatorBackend returned an unexpected error instead of a block or UnsupportedInstruction: {error}",
            case.label
        )),
    }
}

#[test]
fn backends_agree_on_every_fixture_case() {
    compare_every_fixture_case(Options::default());
}

#[test]
fn backends_agree_on_every_fixture_case_with_a_shared_epilogue() {
    compare_every_fixture_case(Options {
        shared_epilogue: true,
        ..Options::default()
    });
}

#[test]
fn body_falling_off_the_end_reports_invalid_branch_target() {
    // movz x0, #42 with no RET: execution leaves the body after one step.
    let code = instruction_bytes(&[0xd280_0540]);

    let interpreter = InterpreterBackend::new();
    let interpreted = interpreter
        .translate(&TranslationRequest {
            code: &code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("interpreter accepts a body without RET");
    let plan = interpreted
        .execution_plan()
        .expect("interpreter returns an execution plan");
    let mut memory = GuestMemory::new().unwrap();
    assert_eq!(
        plan.execute([0; 6], &mut memory, MAX_STEPS),
        Err(TranslationError::InvalidBranchTarget { target: 4 })
    );

    let translator = TranslatorBackend::new();
    let block = translator
        .translate(&TranslationRequest {
            code: &code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("translator accepts a body without RET");
    let machine_code = block.code().expect("translator returns x86_64 code");
    let executable = ExecutableCode::from_code(machine_code).unwrap_or_else(|error| {
        panic!("failed to seal translated code for fall-off body: {error}")
    });
    let mut memory = GuestMemory::new().unwrap();
    let mut context = GuestContext::entered_at(GUEST_ADDRESS);
    context.registers = [0u64; 31];
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
        // SAFETY: `translate` emits a block that follows this signature.
        std::mem::transmute(executable.as_ptr())
    };
    let _ = entry(0, 0, 0, 0, 0, 0, &mut context);
    assert_ne!(
        context.fault, 0,
        "translator must fault with InvalidBranchTarget when the body falls off the end"
    );
}

#[test]
fn every_fixture_is_translated() {
    // v0.9 lowered the variable shifts, which were the last instructions
    // the decoder could produce that the translator refused. No fixture is
    // rejected any more, and this test is what keeps that true: a fixture
    // that needs a new lowering fails here instead of quietly running in
    // the interpreter, which is how a gap stays invisible for a milestone.
    let translator = TranslatorBackend::new();
    for fixture in fixtures() {
        let code = instruction_bytes(fixture.code);
        if let Err(error) = translator.translate(&TranslationRequest {
            code: &code,
            guest_address: GUEST_ADDRESS,
        }) {
            panic!("fixture {} must translate, got {error:?}", fixture.name);
        }
    }
}

/// Serialize every fixture case as JSON for the external oracle harness
/// (`scripts/oracle-harness.py`), which runs the same bodies on an aarch64
/// emulator. Only runs when `ORACLE_DUMP` names an output path, so an ordinary
/// `cargo test` is unchanged.
#[test]
fn dump_fixtures_for_oracle_harness() {
    let Ok(path) = std::env::var("ORACLE_DUMP") else {
        return;
    };
    let interpreter = InterpreterBackend::new();
    let mut out = String::from("[\n");
    let mut first = true;
    for fixture in fixtures() {
        let code = instruction_bytes(fixture.code);
        let words: Vec<String> = fixture
            .code
            .iter()
            .map(|word| format!("\"{word:#010x}\""))
            .collect();
        for case in &fixture.cases {
            let observed = interpreter_run(&interpreter, &code, case);
            let mut initial = String::new();
            let mut final_memory = String::new();
            for (position, (base, bytes)) in oracle_regions(&case.memory).iter().enumerate() {
                if position > 0 {
                    initial.push_str(", ");
                    final_memory.push_str(", ");
                }
                let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                initial.push_str(&format!("{{\"base\": {base}, \"hex\": \"{hex}\"}}"));
                let mut after = String::new();
                for offset in (0..bytes.len()).step_by(8) {
                    let value = observed.memory.read_u64(base + offset as u64).unwrap_or(0);
                    for byte in value.to_le_bytes() {
                        after.push_str(&format!("{byte:02x}"));
                    }
                }
                final_memory.push_str(&format!("{{\"base\": {base}, \"hex\": \"{after}\"}}"));
            }
            let registers: Vec<String> = observed
                .state
                .registers
                .iter()
                .map(|value| value.to_string())
                .collect();
            let flags = observed.state.flags;
            let nzcv = (u8::from(flags.n) << 3)
                | (u8::from(flags.z) << 2)
                | (u8::from(flags.c) << 1)
                | u8::from(flags.v);
            if !first {
                out.push_str(",\n");
            }
            first = false;
            out.push_str(&format!(
                "  {{\"fixture\": {:?}, \"label\": {:?}, \"words\": [{}], \"arguments\": [{}], \"memory\": [{}], \"expected\": {}, \"state\": {{\"registers\": [{}], \"sp\": {}, \"entry_sp\": {}, \"nzcv\": {}, \"memory\": [{}]}}}}",
                fixture.name,
                case.label,
                words.join(", "),
                case.arguments
                    .iter()
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
                initial,
                case.expected,
                registers.join(", "),
                observed.state.sp,
                case.memory.stack_pointer(),
                nzcv,
                final_memory
            ));
        }
    }
    out.push_str("\n]\n");
    std::fs::write(&path, out).expect("write oracle dump");
    eprintln!("oracle dump written to {path}");
}

/// The memory regions the oracle harness reproduces, in order: everything the
/// fixture maps except the interpreter's default stack, which the emulator
/// supplies itself.
fn oracle_regions(memory: &GuestMemory) -> Vec<(u64, Vec<u8>)> {
    memory
        .regions()
        .filter(|(base, _)| *base < 0x7ff0_0000_0000)
        .map(|(base, bytes)| (base, bytes.to_vec()))
        .collect()
}

/// A PLT-shaped stub reaches an imported function in four instructions: `adrp`
/// names a page, `add` names the slot in that page, `ldr` loads what the loader
/// bound there, and `br` goes through the register. Nothing in the stub names
/// the callee, so the interpreter reads the slot out of guest memory and the
/// translator reads it out of the code map. The two must agree, and they agree
/// only if the map records what the loader actually wrote.
#[test]
fn an_indirect_call_through_a_bound_got_slot_agrees_with_the_interpreter() {
    const STUB: [u32; 4] = [
        0xd000_0010, // adrp x16, #0x2000
        0x9100_6210, // add  x16, x16, #0x18   -> slot 0x3018
        0xf940_0211, // ldr  x17, [x16]
        0xd61f_0220, // br   x17
    ];
    const CALLEE: [u32; 2] = [0xd280_0f60, 0xd65f_03c0]; // movz x0, #123; ret
    const SLOT: u64 = 0x3018;
    const STUB_ADDRESS: u64 = 0x1000;
    // The callee sits directly after the stub, so the interpreter's code image
    // is six decodable words with no data in the middle of it.
    const CALLEE_ADDRESS: u64 = 0x1010;

    let words_to_bytes =
        |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };

    // The slot lives in guest memory, where the loader wrote it, and that is the
    // only thing that tells either backend where the call goes.
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut slot_page = vec![0u8; 0x100];
    slot_page[0x18..0x20].copy_from_slice(&CALLEE_ADDRESS.to_le_bytes());
    memory.map_region(0x3000, slot_page).expect("slot page");

    // The interpreter: one image, a real load from the slot, a branch through
    // the register it loaded.
    let mut image = words_to_bytes(&STUB);
    image.extend(words_to_bytes(&CALLEE));
    let interpreter = InterpreterBackend::new();
    let block = interpreter
        .translate(&TranslationRequest {
            code: &image,
            guest_address: STUB_ADDRESS,
        })
        .expect("the interpreter accepts the stub");
    let plan = block
        .execution_plan()
        .expect("the interpreter returns a plan");
    let mut interpreter_memory = memory.clone();
    let interpreted = plan
        .execute_with_state([0; 6], &mut interpreter_memory, MAX_STEPS)
        .expect("the interpreter runs the stub");

    // The translator: two bodies in the map, and the slot recorded as the
    // loader bound it.
    let mut map = CodeMap::new();
    map.insert(STUB_ADDRESS, words_to_bytes(&STUB))
        .expect("stub body");
    map.insert(CALLEE_ADDRESS, words_to_bytes(&CALLEE))
        .expect("callee body");
    map.insert_slot(SLOT, CALLEE_ADDRESS);
    let runtime = TranslationRuntime::new(map);
    let mut translated_memory = memory.clone();
    let mut context = GuestContext::entered_at(STUB_ADDRESS);
    context.registers = [0; 31];
    context.sp = translated_memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut translated_memory;
    let result = runtime
        .call(STUB_ADDRESS, &mut context)
        .expect("the chain returns a result");

    assert_eq!(runtime.refusal(), None, "the call resolved and dispatched");
    // The return value is the failure channel now: the `call` above returned
    // `Ok`, so the run did not fault. `context.fault` stays the block's own
    // record of what it hit, which is why it is not read for the verdict here.
    assert_eq!(interpreted.registers[0], 123, "the interpreter returns 123");
    assert_eq!(
        result, interpreted.registers[0],
        "the translator returns what the interpreter returns"
    );
}
