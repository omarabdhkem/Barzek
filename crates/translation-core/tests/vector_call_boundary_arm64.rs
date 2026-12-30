//! Step 1 of the Advanced SIMD milestone: a 128-bit value survives a call
//! boundary, on both backends, and a second thread gets its own.
//!
//! The vector file is not in the block's frame: it lives in the guest memory the
//! block is handed, one file per sandbox. That is what makes it survive a call -
//! a callee is entered with the same memory - and what makes it thread-local,
//! because two threads do not share a sandbox.
//!
//! The expected values are the architecture's: `DUP Vd.16B, Wn` fills all
//! sixteen lanes with the low byte of `Wn`, so a pattern of `0xab` is sixteen
//! bytes of `0xab`, and `STR Qd, [Xn]` writes those sixteen bytes in order. The
//! two backends agreeing is checked as well, but it is the second check: both of
//! them have agreed on a wrong answer before.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const CALLER: u64 = 0x1000;
const CALLEE: u64 = 0x2000;
const BUFFER: u64 = 0x8000;

/// `str x30, [sp, #-16]!; movi v0.16b, #0xab; str q0, [x2]; bl callee;
///  str q0, [x2, #16]; ldr x30, [sp], #16; ret`.
///
/// The second store is the point: it runs after the call, so the sixteen bytes
/// it writes are the vector register the callee could have destroyed. The
/// caller saves `X30` because the `bl` overwrites it, exactly as real code does;
/// a fixture without the save loops, which is how this one was found.
const CALLER_WORDS: [u32; 7] = [
    0xf81f_0ffe,
    0x4f05_e560,
    0x3d80_0040,
    0x9400_03fd,
    0x3d80_0440,
    0xf841_07fe,
    0xd65f_03c0,
];

/// `str x30, [sp, #-16]!; movi v1.16b, #0; ldr x30, [sp], #16; ret`.
///
/// The callee saves and restores `X30` because a `bl` overwrites it: without the
/// save the caller's own `ret` returns to the instruction after the call, which
/// is a loop rather than a return. The fixture made that mistake first and the
/// run answered `StepBudget`.
const CALLEE_WORDS: [u32; 4] = [0xf81f_0ffe, 0x4f00_e401, 0xf841_07fe, 0xd65f_03c0];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn map() -> CodeMap {
    let mut map = CodeMap::new();
    map.insert(CALLER, bytes(&CALLER_WORDS))
        .expect("the caller maps");
    map.insert(CALLEE, bytes(&CALLEE_WORDS))
        .expect("the callee maps");
    map
}

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(BUFFER, 64).expect("the buffer maps");
    memory
}

fn arguments() -> [u64; 6] {
    // `x2` is the buffer; the pattern comes from the instruction itself, so no
    // input register has to be right for the value to be the architecture's.
    [0, 0, BUFFER, 0, 0, 0]
}

fn translated(map: CodeMap, memory: &mut GuestMemory) -> u64 {
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(CALLER);
    context.registers = [0; 31];
    context.registers[2] = BUFFER;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime
        .call(CALLER, &mut context)
        .expect("the translated chain returns a result")
}

fn interpreted(memory: &mut GuestMemory) -> u64 {
    let caller = bytes(&CALLER_WORDS);
    let callee = bytes(&CALLEE_WORDS);
    let plan = ReferenceInterpreter::compile_unit(&[(CALLER, &caller), (CALLEE, &callee)], CALLER)
        .expect("the interpreter compiles both bodies as one unit");
    plan.execute_with_state(arguments(), memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the call")
        .registers[0]
}

/// The sixteen bytes the guest wrote at `address`.
fn sixteen(memory: &GuestMemory, address: u64) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = memory
            .read_width(address + index as u64, 1)
            .expect("the buffer is mapped") as u8;
    }
    out
}

#[test]
fn a_vector_register_survives_a_call_on_both_backends() {
    let mut memory = sandbox();
    translated(map(), &mut memory);
    assert_eq!(
        sixteen(&memory, BUFFER),
        [0xab; 16],
        "the translator wrote the sixteen lanes before the call"
    );
    assert_eq!(
        sixteen(&memory, BUFFER + 16),
        [0xab; 16],
        "and the same sixteen lanes after it"
    );

    let mut memory = sandbox();
    interpreted(&mut memory);
    assert_eq!(
        sixteen(&memory, BUFFER),
        [0xab; 16],
        "the interpreter wrote the sixteen lanes before the call"
    );
    assert_eq!(
        sixteen(&memory, BUFFER + 16),
        [0xab; 16],
        "and the same sixteen lanes after it"
    );
}

#[test]
fn a_second_sandbox_has_its_own_vector_file() {
    // Two sandboxes are two threads' worth of guest state. The first runs and
    // fills `v0`; the second must not see it, before or after it runs the same
    // code itself.
    let mut first = sandbox();
    translated(map(), &mut first);
    assert_eq!(sixteen(&first, BUFFER), [0xab; 16], "the first ran");

    let mut second = sandbox();
    assert_eq!(
        sixteen(&second, BUFFER),
        [0u8; 16],
        "the second sandbox starts with its buffer untouched"
    );
    assert_eq!(
        second.vector_register(0),
        [0u8; 16],
        "and with its own zeroed v0, not the first sandbox's"
    );

    // The same body in the second sandbox answers the same way, and the first
    // sandbox is unchanged by it.
    let before = sixteen(&first, BUFFER);
    interpreted(&mut second);
    assert_eq!(sixteen(&second, BUFFER), [0xab; 16], "the second ran");
    assert_eq!(
        sixteen(&first, BUFFER),
        before,
        "the first sandbox's memory is its own"
    );
    assert_eq!(
        first.vector_register(0),
        [0xab; 16],
        "and its vector file is its own too"
    );
}
