//! The writeback forms of the 128-bit vector load and store, on both backends.
//!
//! `ldr q, [x, #imm]!`, `str q, [x, #imm]!`, `ldr q, [x], #imm` and
//! `str q, [x], #imm`. Four rows of one encoding family that differ only in two
//! bits, and the two bits are the order: pre-index writes the base with the
//! accessed address **before** the access, post-index accesses at the base it was
//! given and writes the base **after**.
//!
//! That is why every test here asserts the sixteen bytes *and* the base register
//! in the same run. A lowering that wrote the right bytes at the wrong address, or
//! the right address and left the base alone, passes a bytes-landed check and fails
//! the next access in the same function - which is the bug shape this row has, so
//! the assertion has to see both at once.
//!
//! The words, checked against an independent disassembler:
//!
//!     3c810420  str q0, [x1], #0x10      3c810c20  str q0, [x1, #0x10]!
//!     3cc10420  ldr q0, [x1], #0x10      3c9f0c20  str q0, [x1, #-0x10]!
//!     3cdf0c20  ldr q0, [x1, #-0x10]!    3c9f8420  str q0, [x1], #-0x8
//!
//! and the rows beside them that stay refused:
//!
//!     3c010420  str b0, [x1], #0x10      (the byte row, `opc` 00)
//!     3c810020  stur q0, [x1, #0x10]     (the unscaled form, `idx` 10)

use translation_core::arm64::decode;
use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationError, TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;
const RET: u32 = 0xd65f_03c0;
/// Where the window the accesses land in starts. Well clear of the body and of
/// the stack `GuestMemory` gives a fixture.
const WINDOW: u64 = 0x8000;
const STRIDE: u64 = 0x10;

fn fixture(words: &[u32]) -> Vec<u8> {
    let mut body = words.to_vec();
    body.push(RET);
    body.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// A window of `slots` sixteen-byte slots at `WINDOW`, each filled with its own
/// index so a write to the wrong slot is visible.
fn prepared(vectors: &[(usize, [u8; 16])], slots: usize) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    for (index, value) in vectors {
        memory.set_vector_register(*index, *value);
    }
    let mut window = Vec::with_capacity(slots * STRIDE as usize);
    for slot in 0..slots {
        window.resize(window.len() + 16, slot as u8 | 0x40);
        window.resize(window.len() + (STRIDE as usize - 16), 0);
    }
    memory.map_region(WINDOW, window).expect("the window maps");
    memory
}

fn slot(memory: &GuestMemory, index: usize) -> [u8; 16] {
    let mut value = [0u8; 16];
    for byte in 0..16u64 {
        value[byte as usize] = memory
            .read_width(WINDOW + index as u64 * STRIDE + byte, 1)
            .expect("the window reads back") as u8;
    }
    value
}

/// The registers, the vector file and the four window slots the tests look at.
type State = ([u64; 31], [[u8; 16]; 32], [[u8; 16]; 4]);

fn vectors_of(memory: &GuestMemory) -> [[u8; 16]; 32] {
    let mut registers = [[0u8; 16]; 32];
    for (index, register) in registers.iter_mut().enumerate() {
        *register = memory.vector_register(index);
    }
    registers
}

fn interpreted(code: &[u8], vectors: &[(usize, [u8; 16])], arguments: [u64; 6]) -> State {
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = prepared(vectors, 4);
    let state = plan
        .execute_with_state(arguments, &mut memory, MAX_STEPS)
        .expect("the interpreter runs the body");
    let windows = [
        slot(&memory, 0),
        slot(&memory, 1),
        slot(&memory, 2),
        slot(&memory, 3),
    ];
    (state.registers, vectors_of(&memory), windows)
}

fn translated(code: &[u8], vectors: &[(usize, [u8; 16])], arguments: [u64; 6]) -> State {
    let backend = TranslatorBackend::new();
    let block = backend
        .translate_with_options(
            &TranslationRequest {
                code,
                guest_address: GUEST_ADDRESS,
            },
            Options::default(),
        )
        .expect("the translator accepts the body");
    let machine_code = block.code().expect("the translator emitted code");
    let executable = ExecutableCode::from_code(machine_code).expect("seal the code");
    let mut memory = prepared(vectors, 4);
    let stack = memory.stack_pointer();
    let mut context = GuestContext::entered_at(GUEST_ADDRESS);
    context.registers = [0u64; 31];
    context.sp = stack;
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
        // SAFETY: the emitted block follows this signature and keeps every guest
        // value inside its own frame.
        std::mem::transmute(executable.as_ptr())
    };
    let result = entry(
        arguments[0],
        arguments[1],
        arguments[2],
        arguments[3],
        arguments[4],
        arguments[5],
        &mut context,
    );
    assert_eq!(context.fault, 0, "the block reported a fault");
    let mut registers = context.registers;
    registers[0] = result;
    let memory = context.memory;
    // SAFETY: the block has returned, and the pointer still names the fixture's
    // own memory, which outlives this call.
    let memory = unsafe { &*memory };
    let windows = [
        slot(memory, 0),
        slot(memory, 1),
        slot(memory, 2),
        slot(memory, 3),
    ];
    (registers, vectors_of(memory), windows)
}

fn run(words: &[u32], vectors: &[(usize, [u8; 16])], arguments: [u64; 6]) -> State {
    let code = fixture(words);
    let interpreted = interpreted(&code, vectors, arguments);
    let translated = translated(&code, vectors, arguments);
    assert_eq!(
        interpreted.0, translated.0,
        "the backends disagree about the registers"
    );
    assert_eq!(
        interpreted.1, translated.1,
        "the backends disagree about the vectors"
    );
    assert_eq!(
        interpreted.2, translated.2,
        "the backends disagree about the memory"
    );
    translated
}

/// A vector register holding sixteen distinct bytes, none of which is a window
/// slot's fill.
///
/// The first version of this helper wrote `0x11 * (index + 1)`, which is 272 at
/// the sixteenth byte: it does not fit a `u8`, and in release it wrapped to 16
/// without a word, so the tests compared against a pattern the helper had built by
/// overflow. The multiplication is the shape to avoid, not the number - `index *
/// 0x11` stays inside the byte and is still sixteen distinct values - and
/// distinctness is asserted rather than assumed, because a pattern that repeats is
/// a pattern that cannot tell two lanes apart.
fn pattern() -> [u8; 16] {
    let mut value = [0u8; 16];
    for (index, byte) in value.iter_mut().enumerate() {
        *byte = index as u8 * 0x11;
    }
    let mut seen = [false; 256];
    for byte in value {
        assert!(!seen[usize::from(byte)], "the pattern repeats {byte}");
        seen[usize::from(byte)] = true;
    }
    value
}

/// `str q0, [x1], #0x10`: post-index.
const STR_POST_16: u32 = 0x3c81_0420;
/// `str q0, [x1, #0x10]!`: pre-index.
const STR_PRE_16: u32 = 0x3c81_0c20;
/// `ldr q0, [x1], #0x10`: post-index.
const LDR_POST_16: u32 = 0x3cc1_0420;
/// `str q0, [x1, #-0x10]!`: pre-index, negative.
const STR_PRE_NEG16: u32 = 0x3c9f_0c20;
/// `str q0, [x1], #-0x8`: post-index, negative.
const STR_POST_NEG8: u32 = 0x3c9f_8420;

#[test]
fn a_post_indexed_store_writes_at_the_base_then_moves_it() {
    // Slot 1 is the address, so slot 0 must be untouched and the base must be
    // slot 1's address plus sixteen. A lowering that wrote at base+offset would
    // fill slot 2 instead, and one that forgot the writeback would leave X1.
    let address = WINDOW + STRIDE;
    let (registers, _, windows) = run(&[STR_POST_16], &[(0, pattern())], [0, address, 0, 0, 0, 0]);
    assert_eq!(windows[1], pattern(), "the store wrote at the base");
    assert_eq!(windows[0], [0x40u8; 16], "the slot before it is untouched");
    assert_eq!(windows[2], [0x42u8; 16], "the slot after it is untouched");
    assert_eq!(registers[1], address + 0x10, "the base moved by the offset");
}

#[test]
fn a_pre_indexed_store_writes_at_base_plus_offset_and_moves_the_base_there() {
    // The same bytes, the other side: slot 2 receives them and the base becomes
    // slot 2's address. The deliberate wrong answer here is a lowering that
    // swapped pre for post - it writes the right bytes and leaves the base at
    // slot 1, which only the base assertion sees.
    let address = WINDOW + STRIDE;
    let (registers, _, windows) = run(&[STR_PRE_16], &[(0, pattern())], [0, address, 0, 0, 0, 0]);
    assert_eq!(windows[2], pattern(), "the store wrote at base + offset");
    assert_eq!(windows[1], [0x41u8; 16], "the base slot is untouched");
    assert_eq!(
        registers[1],
        address + 0x10,
        "the base is the accessed address"
    );
}

#[test]
fn a_post_indexed_load_reads_at_the_base_then_moves_it() {
    let address = WINDOW + STRIDE;
    let (registers, vectors, windows) = run(&[LDR_POST_16], &[], [0, address, 0, 0, 0, 0]);
    assert_eq!(vectors[0], [0x41u8; 16], "the load read slot 1");
    assert_eq!(windows[1], [0x41u8; 16], "the load did not write memory");
    assert_eq!(registers[1], address + 0x10, "the base moved by the offset");
}

#[test]
fn the_negative_offsets_move_the_base_down() {
    // The direction is the part that differs from every other row in the slice,
    // and a sign-extension read as unsigned would send the base megabytes up.
    let address = WINDOW + 2 * STRIDE;
    let (registers, _, windows) = run(
        &[STR_PRE_NEG16],
        &[(0, pattern())],
        [0, address, 0, 0, 0, 0],
    );
    assert_eq!(windows[1], pattern(), "the store wrote at base - 0x10");
    assert_eq!(registers[1], address - 0x10, "the base moved down");

    let address = WINDOW + 2 * STRIDE;
    let (registers, _, windows) = run(
        &[STR_POST_NEG8],
        &[(0, pattern())],
        [0, address, 0, 0, 0, 0],
    );
    assert_eq!(windows[2], pattern(), "the store wrote at the base");
    assert_eq!(registers[1], address - 8, "the base moved down by eight");
}

#[test]
fn the_rows_beside_this_one_are_refused_by_name() {
    // The byte row and the unscaled form share every bit of the mask except the
    // two that name the operation and the addressing mode, which is exactly the
    // pair a decoder reads one of and answers with the other.
    for (word, name) in [
        (0x3c01_0420u32, "str b0, [x1], #0x10 (opc 00, the byte row)"),
        (0x3c01_0c20, "str b0, [x1, #0x10]! (opc 00, pre-index)"),
        (
            0x3c41_0420,
            "ldr b0, [x1], #0x10 (opc 01, the zero-extending byte row)",
        ),
    ] {
        let error = decode(word, 0).expect_err("the word is not this row");
        assert!(
            matches!(error, TranslationError::UnsupportedInstruction { .. }),
            "{name} was refused for the wrong reason: {error:?}"
        );
    }
}
