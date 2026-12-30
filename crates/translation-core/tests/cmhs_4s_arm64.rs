//! `CMHS Vd.4S, Vn.4S, Vm.4S`: the unsigned compare at 32-bit lanes.
//!
//! The four words the corpus census found decoded-but-unlowered were all this
//! form - `0x6eb63c21`, `0x6eb63e94`, `0x6ebc3c00`, `0x6ebc3f5a`, each appearing
//! once in zlib and nowhere in libc. The byte form has been lowered since
//! `strchr` needed it, with `pminub` and `pcmpeqb`; SSE2 has no unsigned 32-bit
//! minimum, so this form is done lane by lane with a scalar compare.
//!
//! The expected answer is qemu's, from the same five words in a freestanding
//! aarch64 program. The inputs separate the cases the instruction can get wrong:
//! equal, greater, less, and the unsigned edge where `0x80000000` is larger than
//! `0x7fffffff` and a signed compare would say it is smaller.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const A: u64 = 0x8000;
const B: u64 = 0x9000;
const OUT: u64 = 0xa000;

/// `ldr q1, [x0]; ldr q2, [x1]; cmhs v0.4s, v1.4s, v2.4s; str q0, [x2]; ret`.
const WORDS: [u32; 5] = [
    0x3dc0_0001,
    0x3dc0_0022,
    0x6ea2_3c20,
    0x3d80_0040,
    0xd65f_03c0,
];

const LEFT: [u32; 4] = [5, 0x8000_0000, 3, 0xffff_ffff];
const RIGHT: [u32; 4] = [5, 0x7fff_ffff, 7, 0x0000_0001];

/// qemu's answer for those inputs: equal, the unsigned edge, less, greater.
const EXPECTED: [u32; 4] = [0xffff_ffff, 0xffff_ffff, 0, 0xffff_ffff];

fn words() -> Vec<u8> {
    WORDS.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    let left: Vec<u8> = LEFT.iter().flat_map(|lane| lane.to_le_bytes()).collect();
    let right: Vec<u8> = RIGHT.iter().flat_map(|lane| lane.to_le_bytes()).collect();
    memory.map_region(A, left).expect("the first source maps");
    memory.map_region(B, right).expect("the second source maps");
    memory
        .map_region(OUT, vec![0x7e; 16])
        .expect("the destination maps");
    memory
}

fn result(memory: &GuestMemory) -> Vec<u32> {
    (0..4)
        .map(|lane| {
            let mut bytes = [0u8; 4];
            for (index, byte) in bytes.iter_mut().enumerate() {
                *byte = memory
                    .read_width(OUT + lane * 4 + index as u64, 1)
                    .expect("the destination is mapped") as u8;
            }
            u32::from_le_bytes(bytes)
        })
        .collect()
}

#[test]
fn the_thirty_two_bit_unsigned_compare_answers_what_qemu_answers() {
    let mut map = CodeMap::new();
    map.insert(BODY, words()).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut memory = sandbox();
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[0] = A;
    context.registers[1] = B;
    context.registers[2] = OUT;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    runtime
        .call(BODY, &mut context)
        .expect("the translated body returns");
    assert_eq!(
        result(&memory),
        EXPECTED.to_vec(),
        "translator: equal, unsigned edge, less, greater"
    );

    let mut memory = sandbox();
    let plan = ReferenceInterpreter::compile_at(&words(), BODY).expect("the body compiles");
    plan.execute_with_state([A, B, OUT, 0, 0, 0], &mut memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body");
    assert_eq!(
        result(&memory),
        EXPECTED.to_vec(),
        "interpreter: equal, unsigned edge, less, greater"
    );
}
