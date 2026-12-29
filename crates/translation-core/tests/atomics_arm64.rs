//! `CAS` and the exclusive pair, executed on both backends.
//!
//! `README.md`'s atomics row names these forms, and until this file existed the
//! row rested on a reading: the decode arm, the `is_supported` entry, the
//! lowering and the interpreter arm all existed and agreed, and nothing ran a
//! compare-and-swap. A row that says "supported" without a run behind it is the
//! same species as a doc claim the code has passed, one step earlier.
//!
//! What each test asserts: the two backends agree on the whole register file and
//! on the memory image, and then the architecture's own answer - the store
//! landed or it did not, and the register that reports the outcome holds the
//! value the architecture says it holds.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const DATA_ADDRESS: u64 = 0x8000;
const MAX_STEPS: usize = 1_000_000;
const RET: u32 = 0xd65f_03c0;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// `CAS`: `sz 001000 1 L 1 Rs o0 11111 Rn Rt`.
///
/// `sz` picks 4 or 8 bytes. `L` (bit 22) is the acquire bit and `o0` (bit 15) the
/// release bit, which spells `CAS`, `CASA`, `CASL` and `CASAL` in that order. All
/// four are allocated and all four decode.
const fn cas(size_log: u32, acquire: bool, release: bool, rs: u8, rn: u8, rt: u8) -> u32 {
    (size_log << 30)
        | 0x0800_0000
        | 0x0080_0000
        | ((acquire as u32) << 22)
        | 0x0020_0000
        | ((rs as u32) << 16)
        | ((release as u32) << 15)
        | (0x1f << 10)
        | ((rn as u32) << 5)
        | rt as u32
}

/// `LDXR`: the exclusive group with the load bit set and the status field
/// unused. Bit 22 selects load from store, and bit 15 is the acquire bit, which
/// this decoder does not mask because the ordering is a hint at one thread:
/// `LDAXR` is this word with bit 15 set, and it decodes to the same instruction.
const fn load_exclusive(size_log: u32, rn: u8, rt: u8) -> u32 {
    (size_log << 30)
        | 0x0800_0000
        | (1 << 22)
        | (0x1f << 16)
        | (0x1f << 10)
        | ((rn as u32) << 5)
        | rt as u32
}

/// `STXR`: the same group with `L` clear, and `Rs` naming the status register.
/// `STLXR` is this word with bit 15 set.
const fn store_exclusive(size_log: u32, rs: u8, rn: u8, rt: u8) -> u32 {
    (size_log << 30)
        | 0x0800_0000
        | ((rs as u32) << 16)
        | (0x1f << 10)
        | ((rn as u32) << 5)
        | rt as u32
}

/// `LDAXR` and `STLXR`: the same words with the ordering bit set.
const fn load_exclusive_acquire(size_log: u32, rn: u8, rt: u8) -> u32 {
    load_exclusive(size_log, rn, rt) | (1 << 15)
}

const fn store_exclusive_release(size_log: u32, rs: u8, rn: u8, rt: u8) -> u32 {
    store_exclusive(size_log, rs, rn, rt) | (1 << 15)
}

fn memory_with(contents: &[u8]) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(DATA_ADDRESS, contents.to_vec())
        .expect("data region");
    memory
}

fn interpreted(code: &[u8], arguments: [u64; 6], memory: &GuestMemory) -> ([u64; 31], u64) {
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = memory.clone();
    let state = plan
        .execute_with_state(arguments, &mut memory, MAX_STEPS)
        .expect("the interpreter runs the body");
    (
        state.registers,
        memory.read_u64(DATA_ADDRESS).expect("the data word"),
    )
}

fn translated(code: &[u8], arguments: [u64; 6], memory: &GuestMemory) -> ([u64; 31], u64) {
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
    let mut memory = memory.clone();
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
    (
        registers,
        memory.read_u64(DATA_ADDRESS).expect("the data word"),
    )
}

/// Run one body on both backends from the same state, require them to agree, and
/// hand back the state so the test can assert the architecture's answer.
fn run(words: &[u32], arguments: [u64; 6], memory: &GuestMemory) -> ([u64; 31], u64) {
    let mut body = words.to_vec();
    body.push(RET);
    let code = bytes(&body);
    let interpreted = interpreted(&code, arguments, memory);
    let translated = translated(&code, arguments, memory);
    assert_eq!(
        translated.0, interpreted.0,
        "the two backends disagree about the general-purpose registers"
    );
    assert_eq!(
        translated.1, interpreted.1,
        "the two backends disagree about memory"
    );
    translated
}

/// The eight bytes at the data address, little-endian, as a u64.
const BEFORE: u64 = 0x8877_6655_4433_2211;

fn data() -> GuestMemory {
    memory_with(&BEFORE.to_le_bytes())
}

#[test]
fn compare_and_swap_lands_when_the_value_matches() {
    // Four bytes and eight bytes, the two widths `CAS` has. `X2` is the
    // comparand and `X3` the value to store; `X1` holds the address.
    for (size_log, width, expected) in [
        (0b10, 4u64, 0x8877_6655_dead_beefu64),
        (0b11, 8u64, 0x0102_0304_0506_0708u64),
    ] {
        let word = cas(size_log, false, false, 2, 1, 3);
        let comparand = if width == 8 {
            BEFORE
        } else {
            BEFORE & u64::from(u32::MAX)
        };
        let new_value = if width == 8 {
            0x0102_0304_0506_0708
        } else {
            0xdead_beef
        };
        let (registers, memory) = run(
            &[word],
            [0, DATA_ADDRESS, comparand, new_value, 0, 0],
            &data(),
        );
        assert_eq!(
            memory, expected,
            "width {width}: the matching store lands, and only its bytes change"
        );
        assert_eq!(
            registers[2], comparand,
            "width {width}: a successful swap leaves the comparand register alone"
        );
        assert_eq!(
            registers[3], new_value,
            "width {width}: and the value register too"
        );
    }
}

#[test]
fn compare_and_swap_leaves_memory_alone_when_the_value_differs() {
    for size_log in [0b10u32, 0b11] {
        let word = cas(size_log, false, false, 2, 1, 3);
        let (registers, memory) = run(
            &[word],
            [0, DATA_ADDRESS, 0x1111_2222_3333_4444, 0xdead_beef, 0, 0],
            &data(),
        );
        assert_eq!(memory, BEFORE, "a mismatch writes nothing, at either width");
        // The observed value lands in the comparand register, zero-extended from
        // the width the compare used: a 32-bit CAS leaves the low word.
        let observed = if size_log == 0b11 {
            BEFORE
        } else {
            u64::from(BEFORE as u32)
        };
        assert_eq!(
            registers[2], observed,
            "the observed value goes into the comparand register, which is how a retry loop learns it"
        );
        assert_eq!(
            registers[3], 0xdead_beef,
            "the value register keeps what it would have stored"
        );
    }
}

#[test]
fn every_cas_ordering_lowers_the_same_way() {
    // `CAS`, `CASA`, `CASL` and `CASAL`: one thread, so the ordering bits change
    // nothing. `CASL` was the one the decoder refused, so its row here is the
    // test that the guard is gone.
    for (acquire, release) in [(false, false), (true, false), (false, true), (true, true)] {
        let word = cas(0b10, acquire, release, 2, 1, 3);
        let (_, memory) = run(
            &[word],
            [0, DATA_ADDRESS, u64::from(BEFORE as u32), 0xaabb_ccdd, 0, 0],
            &data(),
        );
        assert_eq!(
            memory, 0x8877_6655_aabb_ccddu64,
            "ordering acquire={acquire} release={release}: the swap lands"
        );
    }
}

#[test]
fn the_exclusive_pair_lands_at_every_width() {
    // `LDXR` takes the monitor on the address, `STXR` lands while it is still
    // held there and reports zero. The value stored is `X2`, so a store that
    // never happened would leave the old bytes in place and still report success.
    for (size_log, width, new_value, expected) in [
        (
            0b00,
            1usize,
            0x0000_0000_0000_00aau64,
            0x8877_6655_4433_22aau64,
        ),
        (0b01, 2, 0x0000_0000_0000_bbaau64, 0x8877_6655_4433_bbaau64),
        (0b10, 4, 0x0000_0000_ddcc_bbaau64, 0x8877_6655_ddcc_bbaau64),
        (0b11, 8, 0x0102_0304_0506_0708u64, 0x0102_0304_0506_0708u64),
    ] {
        let (registers, memory) = run(
            &[
                load_exclusive(size_log, 1, 0),
                store_exclusive(size_log, 4, 1, 2),
            ],
            [0, DATA_ADDRESS, new_value, 0, 0xdead_beef_dead_beef, 0],
            &data(),
        );
        assert_eq!(registers[4], 0, "width {width}: the store reports success");
        assert_eq!(
            memory, expected,
            "width {width}: the value register's low bytes reach memory"
        );
    }
}

#[test]
fn a_store_exclusive_without_the_load_reports_failure_and_writes_nothing() {
    for size_log in [0b00u32, 0b01, 0b10, 0b11] {
        let (registers, memory) = run(
            &[store_exclusive(size_log, 4, 1, 2)],
            [0, DATA_ADDRESS, 0xdead_beef_dead_beef, 0, 0, 0],
            &data(),
        );
        assert_eq!(
            registers[4], 1,
            "no monitor was taken, so the store reports one"
        );
        assert_eq!(memory, BEFORE, "and it writes nothing");
    }
}

#[test]
fn the_acquire_and_release_spellings_of_the_exclusive_pair_execute() {
    // `LDAXR` and `STLXR` are the plain pair with bit 15 set. One thread has
    // nothing to order against, so the answer has to be the plain pair's answer,
    // and a decoder that refused these words would refuse the spellings a
    // compiler emits for an `Acquire` load and a `Release` store.
    for (size_log, width, new_value, expected) in [
        (
            0b00,
            1usize,
            0x0000_0000_0000_00aau64,
            0x8877_6655_4433_22aau64,
        ),
        (0b01, 2, 0x0000_0000_0000_bbaau64, 0x8877_6655_4433_bbaau64),
        (0b10, 4, 0x0000_0000_ddcc_bbaau64, 0x8877_6655_ddcc_bbaau64),
        (0b11, 8, 0x0102_0304_0506_0708u64, 0x0102_0304_0506_0708u64),
    ] {
        let (registers, memory) = run(
            &[
                load_exclusive_acquire(size_log, 1, 0),
                store_exclusive_release(size_log, 4, 1, 2),
            ],
            [0, DATA_ADDRESS, new_value, 0, 0xdead_beef_dead_beef, 0],
            &data(),
        );
        assert_eq!(
            registers[4], 0,
            "width {width}: the ordered store reports success"
        );
        assert_eq!(
            memory, expected,
            "width {width}: and lands the value register's low bytes"
        );
    }
}

#[test]
fn casl_executes_and_answers_exactly_as_casa_does() {
    // `CASL` is `CASA` with the release bit set instead of the acquire bit. At
    // one thread neither orders anything, so the two must leave the same
    // registers and the same memory - compared here against each other, not each
    // against a hand-written expectation, because a decoder that read the wrong
    // bit would otherwise pass by doing the same wrong thing twice. The last
    // assertion pins what they agree on.
    for size_log in [0b10u32, 0b11] {
        let (comparand, value, expected) = if size_log == 0b11 {
            (BEFORE, 0x0102_0304_0506_0708u64, 0x0102_0304_0506_0708u64)
        } else {
            (
                u64::from(BEFORE as u32),
                0xdead_beef,
                0x8877_6655_dead_beefu64,
            )
        };
        let arguments = [0, DATA_ADDRESS, comparand, value, 0, 0];
        let (casa_registers, casa_memory) =
            run(&[cas(size_log, true, false, 2, 1, 3)], arguments, &data());
        let (casl_registers, casl_memory) =
            run(&[cas(size_log, false, true, 2, 1, 3)], arguments, &data());
        assert_eq!(
            casl_registers,
            casa_registers,
            "width {}: CASL and CASA disagree about the registers",
            1usize << size_log
        );
        assert_eq!(
            casl_memory,
            casa_memory,
            "width {}: CASL and CASA disagree about memory",
            1usize << size_log
        );
        assert_eq!(
            casl_memory,
            expected,
            "width {}: and the swap they agree on is the one the architecture asks for",
            1usize << size_log
        );
    }
}
