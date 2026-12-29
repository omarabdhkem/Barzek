//! A branch that leaves its body backwards, to a body the map holds.
//!
//! The unit's branch validation used to reject a branch on its body-relative
//! arithmetic before asking whether the address it names was reachable, so a
//! backward branch to a body the image holds was refused as an invalid target.
//! A forward branch out of the body has always been allowed, and since #202 a
//! call that leaves a body dispatches into another body; a backward branch is the
//! same situation pointing the other way.
//!
//! These are behavioural: the chain is run, and the value the earlier body leaves
//! is what comes back.

use translation_core::{
    CodeMap, EngineError, GuestContext, GuestMemory, STEP_BUDGET_FAULT, TranslationRuntime,
};

fn context(memory: &mut GuestMemory) -> GuestContext {
    let mut context = GuestContext::dispatched();
    context.registers = [0; 31];
    context.sp = memory.stack_pointer();
    context.memory = memory;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context
}

fn words(instructions: &[u32]) -> Vec<u8> {
    instructions
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

/// A backward branch to an earlier body: the branch runs, the earlier body's value
/// comes back, and the chain ends without a fault.
#[test]
fn a_backward_branch_to_an_earlier_body_runs() {
    const EARLIER: u64 = 0x1000;
    const LATER: u64 = 0x2000;
    let mut map = CodeMap::new();
    // movz x0, #7; ret
    map.insert(EARLIER, words(&[0xd280_00e0, 0xd65f_03c0]))
        .expect("the earlier body");
    // b 0x1000, which is 0x1000 bytes before this instruction.
    let displacement = ((EARLIER as i64 - LATER as i64) / 4) as u32 & 0x03ff_ffff;
    map.insert(LATER, words(&[0x1400_0000 | displacement]))
        .expect("the later body");

    let runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = context(&mut memory);
    assert_eq!(
        runtime
            .call(LATER, &mut context)
            .expect("the chain returns a result"),
        7,
        "the earlier body's value comes back through a backward branch"
    );
    assert_eq!(context.fault, 0, "the chain finished without a fault");
}

/// The refusal the reordering must not open: a backward branch to an address no
/// region covers is still refused, and the refusal names that address.
#[test]
fn a_backward_branch_outside_the_image_is_still_refused() {
    const BODY: u64 = 0x1000;
    let mut map = CodeMap::new();
    // b -0x2000: an address below every region.
    let displacement = (-0x2000i64 / 4) as u32 & 0x03ff_ffff;
    map.insert(BODY, words(&[0x1400_0000 | displacement]))
        .expect("the body");

    let runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = context(&mut memory);
    let error = runtime
        .call(BODY, &mut context)
        .expect_err("a branch outside the image is refused, not answered");
    assert!(
        matches!(error, EngineError::CallTarget { .. }),
        "the refusal is the call-target one: {error}"
    );
    assert_eq!(
        context.fault,
        translation_core::runtime::CALL_TARGET_FAULT,
        "a branch to an address outside the image keeps its refusal"
    );
    assert!(
        matches!(
            runtime.refusal(),
            Some(translation_core::TranslationError::InvalidBranchTarget { .. })
        ),
        "the refusal is the branch-target one, got {:?}",
        runtime.refusal()
    );
}

/// The budget is untouched by the reordering: a backward branch that loops still
/// ends on the step budget rather than running forever.
#[test]
fn a_backward_branch_that_loops_trips_the_budget() {
    const FIRST: u64 = 0x1000;
    const SECOND: u64 = 0x2000;
    let mut map = CodeMap::new();
    // b 0x2000
    let forward = ((SECOND as i64 - FIRST as i64) / 4) as u32 & 0x03ff_ffff;
    map.insert(FIRST, words(&[0x1400_0000 | forward]))
        .expect("the first body");
    // b 0x1000
    let backward = ((FIRST as i64 - SECOND as i64) / 4) as u32 & 0x03ff_ffff;
    map.insert(SECOND, words(&[0x1400_0000 | backward]))
        .expect("the second body");

    let runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = context(&mut memory);
    let error = runtime
        .call(FIRST, &mut context)
        .expect_err("a loop made of backward branches ends on the budget");
    assert!(
        matches!(error, EngineError::StepBudget { .. }),
        "the loop ends because the budget ran out, not for another reason: {error}"
    );
    assert_eq!(
        context.fault, STEP_BUDGET_FAULT,
        "a loop made of backward branches still ends on the budget"
    );
}
