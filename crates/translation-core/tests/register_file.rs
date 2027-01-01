//! The guest register file at a call boundary.
//!
//! The entry loads the guest registers from the context and the epilogue writes
//! them back. A change that made either of those move only the registers a body
//! touches would be invisible to every test that checks a return value: a body
//! that does not write `X20` must leave `X20` bit-identical, and a mask that gets
//! that wrong produces a plausible wrong answer rather than a fault.
//!
//! This is the assertion such a change fails and nothing else would. It goes
//! through `TranslationRuntime::call`, so the entry and the epilogue are both on
//! the path, which a unit translation on its own would not exercise.

use translation_core::{CodeMap, GuestContext, GuestMemory, TranslationRuntime};

fn words(instructions: &[u32]) -> Vec<u8> {
    instructions
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

fn context(memory: &mut GuestMemory) -> GuestContext {
    let mut context = GuestContext::dispatched();
    context.registers = [0; 31];
    context.sp = memory.stack_pointer();
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    context
}

/// Every register carries a distinct value, and only `X0` comes back different.
#[test]
fn a_body_that_writes_one_register_leaves_the_other_thirty_bit_identical() {
    let mut map = CodeMap::new();
    // movz x0, #123; ret
    map.insert(0x1000, words(&[0xd280_0f60, 0xd65f_03c0]))
        .expect("the leaf body");
    let runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = context(&mut memory);
    for (index, register) in context.registers.iter_mut().enumerate() {
        *register = 0x1000_0000_0000_0000 + index as u64;
    }
    let before = context.registers;

    assert_eq!(
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result"),
        123
    );
    assert_eq!(context.fault, 0, "the body finished without a fault");
    assert_eq!(context.registers[0], 123, "X0 is the body's result");
    for (index, was) in before.iter().enumerate().take(31).skip(1) {
        assert_eq!(
            context.registers[index], *was,
            "X{index} came back as {:#x}, not {:#x}: the register file at the \
             boundary is not the caller's",
            context.registers[index], *was
        );
    }
    assert_eq!(context.flags, 0, "the flags are the caller's");
}

/// The other half of the same property: a register the body *does* write has to
/// come back with the body's value. A mask that omits it loses the guest's write
/// and leaves the caller's old value in its place, which is the failure a test
/// that only checks `X0` cannot see.
#[test]
fn a_body_that_writes_a_register_has_that_write_visible() {
    let mut map = CodeMap::new();
    // movz x20, #7; movz x0, #123; ret
    map.insert(0x1000, words(&[0xd280_00f4, 0xd280_0f60, 0xd65f_03c0]))
        .expect("the body");
    let runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = context(&mut memory);
    for (index, register) in context.registers.iter_mut().enumerate() {
        *register = 0x3000_0000_0000_0000 + index as u64;
    }

    assert_eq!(
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result"),
        123
    );
    assert_eq!(context.fault, 0);
    assert_eq!(
        context.registers[20], 7,
        "the body wrote X20 and the write is lost: a mask that omits a written \
         register leaves the caller's value in its place"
    );
}

/// The same through a chain: the callee writes `X0` and the caller's `X1..=X30`
/// are still the values the host set, because the chain commits and restores the
/// frame at every body it enters.
#[test]
fn a_chain_leaves_the_registers_it_does_not_write_bit_identical() {
    let mut map = CodeMap::new();
    // stp x29, x30, [sp, #-16]!; bl +0x3c (-> 0x1100); ldp x29, x30, [sp], #16; ret
    // The caller is two bodies: a chain re-enters it at the instruction after its
    // call, so the map names that address, and a region cannot overlap another.
    map.insert(0x1000, words(&[0xa9bf_7bfd, 0x9400_003f]))
        .expect("the caller's entry");
    map.insert(0x1008, words(&[0xa8c1_7bfd, 0xd65f_03c0]))
        .expect("the caller's continuation");
    // movz x0, #123; ret
    map.insert(0x1100, words(&[0xd280_0f60, 0xd65f_03c0]))
        .expect("the callee");

    let runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = context(&mut memory);
    for (index, register) in context.registers.iter_mut().enumerate() {
        *register = 0x2000_0000_0000_0000 + index as u64;
    }
    let before = context.registers;

    assert_eq!(
        runtime
            .call(0x1000, &mut context)
            .expect("the chain returns a result"),
        123
    );
    assert_eq!(context.fault, 0);
    for (index, was) in before.iter().enumerate().take(31).skip(1) {
        assert_eq!(
            context.registers[index], *was,
            "X{index} came back as {:#x}, not {:#x}, across a chain",
            context.registers[index], *was
        );
    }
}
