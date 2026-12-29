//! One epilogue per block, jumped to from every exit, must be the same block.
//!
//! The two emission shapes differ in their bytes and in nothing they promise:
//! the same guest body, run through either, leaves the same guest state behind
//! and reports the same fault. These tests hold the engine to that, and hold the
//! shape itself to the thing it exists for - one copy of the epilogue instead of
//! one per exit path.

use std::ffi::CStr;

use proxy_bridge::abi::native_bridge_itf;
use proxy_bridge::abi_bridge::create_translated_trampoline;
use translation_core::{Options, TranslationRequest, TranslatorBackend};

fn last_error() -> String {
    // SAFETY: getError returns a live thread-local NUL-terminated string.
    unsafe { CStr::from_ptr(native_bridge_itf().as_ref().unwrap().get_error.unwrap()()) }
        .to_string_lossy()
        .into_owned()
}

const SHARED: Options = Options {
    shared_epilogue: true,
    watched_register: None,
};
const INLINE: Options = Options {
    shared_epilogue: false,
    watched_register: None,
};

fn translate(code: &[u32], options: Options) -> Vec<u8> {
    let bytes: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
    let block = TranslatorBackend::new()
        .translate_with_options(
            &TranslationRequest {
                code: &bytes,
                guest_address: 0,
            },
            options,
        )
        .expect("the body lowers");
    block.code().expect("a lowered block has bytes").to_vec()
}

/// The epilogue begins by loading the context pointer from its frame slot
/// (`mov 0x108(%rsp),%r11`) and then guest X0 (`mov 0x0(%rsp),%rax`). Counting
/// that pair counts copies of the epilogue and not the context loads the fault
/// check performs, which are followed by a compare instead.
fn epilogue_copies(block: &[u8]) -> usize {
    // The epilogue's tail: `add rsp, 0x168` (FRAME_SIZE, 360) then `ret`.
    // Nothing else in a block adds the frame back and returns, so counting it
    // counts copies of the epilogue and not the register reloads after a call.
    const TAIL: [u8; 8] = [0x48, 0x81, 0xc4, 0x68, 0x01, 0x00, 0x00, 0xc3];
    block.windows(8).filter(|window| *window == TAIL).count()
}

#[test]
fn the_shared_shape_emits_one_epilogue_and_the_inline_shape_one_per_access() {
    // ldr x0, [x1]; ldr x2, [x1]; ret - two faultable accesses, so two exit
    // paths carry a copy of the epilogue when the shape is inline.
    let code = [0xf940_0020u32, 0xf940_0022, 0xd65f_03c0];
    let inline = translate(&code, INLINE);
    let shared = translate(&code, SHARED);

    // Four copies: one per faultable access, and two for the block's own exit,
    // because the return dispatch has two ways out - the return that ends the
    // chain and the return that hands its address to the dispatcher - and each
    // carries a copy when the shape is inline.
    assert_eq!(
        epilogue_copies(&inline),
        4,
        "the inline shape carries one copy per faultable access, plus both of the block's own exits"
    );
    assert_eq!(
        epilogue_copies(&shared),
        1,
        "the shared shape carries exactly one copy for the whole block"
    );
    assert!(
        shared.len() < inline.len(),
        "the shared shape must be smaller: {} bytes against {}",
        shared.len(),
        inline.len()
    );
}

#[test]
#[cfg(target_arch = "x86_64")]
fn both_shapes_return_the_same_value_from_a_clean_run() {
    // movz x0, #123; ret
    let code = [0xd280_0f60u32, 0xd65f_03c0];
    let mut results = Vec::new();
    for options in [INLINE, SHARED] {
        let block = translate(&code, options);
        let executable = create_translated_trampoline(&block, 0).expect("seal the trampoline");
        // SAFETY: the trampoline takes guest X0..X5 and returns guest X0 in RAX.
        let run: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
            unsafe { std::mem::transmute(executable.as_ptr()) };
        results.push(run(0, 0, 0, 0, 0, 0));
    }
    assert_eq!(results[0], 123);
    assert_eq!(
        results[1], results[0],
        "the shapes must agree on the result"
    );
}

#[test]
#[cfg(target_arch = "x86_64")]
fn both_shapes_report_the_same_fault_from_a_faulting_access() {
    // ldr x0, [x1]; ret, with X1 unmapped: the fault path is the one that
    // carries a copy of the epilogue inline, so this is the case the shared
    // shape could get wrong.
    let code = [0xf940_0020u32, 0xd65f_03c0];
    let mut reports = Vec::new();
    for options in [INLINE, SHARED] {
        let block = translate(&code, options);
        let executable = create_translated_trampoline(&block, 0).expect("seal the trampoline");
        // SAFETY: the trampoline takes guest X0/X1 and returns guest X0 in RAX.
        let load: extern "C" fn(u64, u64) -> u64 =
            unsafe { std::mem::transmute(executable.as_ptr()) };
        let value = load(0, 0x1000);
        reports.push((value, last_error()));
    }
    assert_eq!(
        reports[0].0,
        u64::MAX,
        "an unmapped load returns the sentinel"
    );
    assert_eq!(
        reports[1].0, reports[0].0,
        "the shapes must agree on the result"
    );
    assert_eq!(
        reports[1].1, reports[0].1,
        "the shapes must report the same fault"
    );
    assert!(
        reports[0].1.contains("fault"),
        "the fault is named: {}",
        reports[0].1
    );
}
