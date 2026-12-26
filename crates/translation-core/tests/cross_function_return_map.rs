//! A callee in another body, entered by a call and returning to its caller.
//!
//! This is the fixture the call contract names: the caller's `bl` leaves its own
//! byte range, the callee is a separate body translated because a code map said
//! where it lives, and its `ret` returns to the instruction after the call in the
//! caller. Before the map entry point existed this body was refused as a branch
//! target outside the body being translated, which is what the second test here
//! still records.

use translation_core::arm64::decode;
use translation_core::{
    CodeMap, ExecutableCode, GuestContext, GuestMemory, TranslationBackend, TranslationError,
    TranslationRequest, TranslatorBackend,
};

/// `stp x29, x30, [sp, #-16]!; bl +16; ldp x29, x30, [sp], #16; ret`
const CALLER: [u32; 4] = [0xa9bf_7bfd, 0x9400_0004, 0xa8c1_7bfd, 0xd65f_03c0];
/// `nop`, the four bytes between the caller's last instruction and the callee.
const GAP: [u32; 1] = [0xd503_201f];
/// `movz x0, #123; ret`, sixteen bytes past the `bl`: address 20, outside the
/// caller's own sixteen bytes.
const CALLEE: [u32; 2] = [0xd280_0f60, 0xd65f_03c0];

fn image() -> Vec<u8> {
    CALLER
        .iter()
        .chain(GAP.iter())
        .chain(CALLEE.iter())
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

fn map() -> CodeMap {
    let mut map = CodeMap::new();
    map.insert(0, image())
        .expect("one region holding both bodies");
    map
}

#[test]
fn a_callee_in_another_body_returns_to_its_caller() {
    let map = map();
    // The call names address 20, which is the callee's body and outside the
    // caller's sixteen bytes.
    let block = TranslatorBackend::new()
        .translate_from_map(&map, 0)
        .expect("a caller whose callee is a separate body should lower");
    let executable = ExecutableCode::from_code(block.code().expect("native code"))
        .expect("seal the translated unit");
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext {
        registers: [0; 31],
        sp: memory.stack_pointer(),
        flags: 0,
        fault: 0,
        memory: &mut memory,
    };
    let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
        // SAFETY: the block follows the ABI documented on `translate`.
        std::mem::transmute(executable.as_ptr())
    };
    let result = entry(0, 0, 0, 0, 0, 0, &mut context);
    assert_eq!(
        result, 123,
        "the callee's value comes back through the caller"
    );
    assert_eq!(context.fault, 0);
    assert_eq!(
        context.sp,
        memory.stack_pointer(),
        "the caller restored the stack pointer it saved"
    );
}

#[test]
fn the_same_bytes_through_the_single_body_entry_are_still_refused() {
    // The caller alone, without the map that says where address 20 lives, is a
    // branch target outside the body: the refusal this fixture used to meet, kept
    // here so the difference between the two entry points stays visible.
    let bytes = image()[..CALLER.len() * 4].to_vec();
    assert_eq!(
        TranslatorBackend::new().translate(&TranslationRequest {
            code: &bytes,
            guest_address: 0,
        }),
        Err(TranslationError::InvalidBranchTarget { target: 20 })
    );
    assert!(decode(CALLER[1], 4).is_ok(), "the call decodes");
}
