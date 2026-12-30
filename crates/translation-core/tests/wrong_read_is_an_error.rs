//! Step 5 of the repair plan: a wrong read is an error, not a number.
//!
//! The engine's own channel used to be a value with a fault riding beside it on
//! the context, so a caller that read only the value could not tell a fault from
//! a result - and a guest may legitimately return `u64::MAX`, which is the value
//! the bridge used to mean "failed". These two tests are the pair that makes the
//! distinction real: the same entry point returns `Err` for the fault and `Ok`
//! for the value, and the value in the second test is `u64::MAX` on purpose.

use translation_core::{CodeMap, EngineError, GuestContext, GuestMemory, TranslationRuntime};

/// Where the one body in these tests is mapped.
const BODY: u64 = 0x1000;

fn map_of(words: &[u32]) -> CodeMap {
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let mut map = CodeMap::new();
    map.insert(BODY, bytes).expect("one region");
    map
}

fn context(memory: &mut GuestMemory) -> GuestContext {
    let mut context = GuestContext::dispatched();
    context.registers = [0; 31];
    context.sp = memory.stack_pointer();
    context.memory = memory;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context
}

#[test]
fn a_read_of_memory_the_guest_does_not_own_is_an_error_with_its_address() {
    // `ldr x0, [x1]; ret`, with `x1` naming an address outside every mapped
    // region. The address is the guest's own, so the error can name it.
    let runtime = TranslationRuntime::new(map_of(&[0xf940_0020, 0xd65f_03c0]));
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = context(&mut memory);
    context.registers[1] = 0xdead_0000;

    match runtime.call_checked(BODY, &mut context) {
        Err(EngineError::GuestMemory {
            address: Some(address),
            pc,
        }) => {
            assert_eq!(
                address, 0xdead_0000,
                "the error names the address the guest used"
            );
            assert_eq!(
                pc,
                Some(BODY),
                "the error names the instruction that used it, which here is the first one"
            );
        }
        other => panic!("a wrong read has to be an error, not a value: {other:?}"),
    }
}

#[test]
fn a_function_that_returns_u64_max_returns_a_result_and_not_an_error() {
    // `movn x0, #0; ret` returns `u64::MAX` with no fault. This is the case that
    // made a value-shaped error unusable: the same number is a legitimate answer,
    // so the answer and the failure have to be different shapes.
    let runtime = TranslationRuntime::new(map_of(&[0x9280_0000, 0xd65f_03c0]));
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = context(&mut memory);

    match runtime.call_checked(BODY, &mut context) {
        Ok(value) => assert_eq!(
            value,
            u64::MAX,
            "the guest's own answer comes back unchanged"
        ),
        Err(error) => panic!("a guest that answers u64::MAX has not failed: {error}"),
    }
}

#[test]
fn the_error_renders_without_naming_a_fault_code() {
    // The bridge renders its `getError` text from this one place, so the wording
    // is part of the contract a reader sees. A fault code is an ABI detail and
    // says nothing to whoever is reading the log.
    let runtime = TranslationRuntime::new(map_of(&[0xf940_0020, 0xd65f_03c0]));
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = context(&mut memory);
    context.registers[1] = 0xdead_0000;

    let error = runtime
        .call_checked(BODY, &mut context)
        .expect_err("the read faults");
    let text = error.to_string();
    // The instruction's address is part of the sentence now: a fault that
    // named only the address left the reader to guess which of a body's
    // accesses it was.
    assert_eq!(
        text,
        "guest memory access failed at 0xdead0000, in the instruction at 0x1000"
    );
    assert!(
        !text.contains("fault 1"),
        "the text names what happened rather than the code: {text}"
    );
}

/// A fault names the instruction that touched memory, not the block it was in.
///
/// This body faults on its **second** instruction on purpose. A body that
/// faulted on its first would pass with the block entry hard-coded into the
/// error, and a hard-coded block entry is a plausible number that would make
/// every fault in a long body point at the same place. Do not simplify this
/// test to one instruction.
#[test]
fn a_fault_names_the_instruction_that_touched_memory() {
    // `movz x0, #1; ldr x0, [x1]; ret` - the load is at BODY + 4, and it is the
    // load that faults.
    let runtime = TranslationRuntime::new(map_of(&[0xd280_0020, 0xf940_0020, 0xd65f_03c0]));
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = context(&mut memory);
    context.registers[1] = 0xdead_0000;

    match runtime.call_checked(BODY, &mut context) {
        Err(EngineError::GuestMemory {
            address: Some(address),
            pc,
        }) => {
            assert_eq!(address, 0xdead_0000, "the address the guest used");
            assert_eq!(
                pc,
                Some(BODY + 4),
                "the fault names the load, not the block entry at {BODY:#x}"
            );
        }
        other => panic!("the load has to be an error: {other:?}"),
    }
}
