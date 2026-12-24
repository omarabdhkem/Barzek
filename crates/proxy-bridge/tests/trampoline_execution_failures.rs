use std::ffi::CStr;

use proxy_bridge::abi::native_bridge_itf;
use proxy_bridge::abi_bridge::{create_trampoline, create_translated_trampoline};
use translation_core::{
    ReferenceInterpreter, TranslationBackend, TranslationRequest, TranslatorBackend,
};

fn last_error() -> String {
    // SAFETY: getError returns a live thread-local NUL-terminated string.
    unsafe { CStr::from_ptr(native_bridge_itf().as_ref().unwrap().get_error.unwrap()()) }
        .to_string_lossy()
        .into_owned()
}

#[test]
#[cfg(target_arch = "x86_64")]
fn interpreter_trampoline_reports_guest_execution_failure() {
    let code = [0xf940_0020u32, 0xd65f_03c0]; // ldr x0, [x1]; ret
    let bytes: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
    let plan = std::sync::Arc::new(ReferenceInterpreter::compile(&bytes).unwrap());
    let (executable, _plan) = create_trampoline(plan).unwrap();
    // SAFETY: the trampoline takes six u64 arguments and returns a u64.
    let load: extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(executable.as_ptr()) };

    assert_eq!(load(0, 0x1000), u64::MAX);
    let error = last_error();
    assert!(error.contains("execution"), "unexpected error: {error}");
    assert!(
        error.contains("memory"),
        "error should name the guest memory fault: {error}"
    );

    let zero_code = [0xd280_0000u32, 0xd65f_03c0]; // movz x0, #0; ret
    let zero_bytes: Vec<u8> = zero_code
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    let zero_plan = std::sync::Arc::new(ReferenceInterpreter::compile(&zero_bytes).unwrap());
    let (zero_executable, _zero_plan) = create_trampoline(zero_plan).unwrap();
    // SAFETY: the trampoline takes six u64 arguments and returns a u64.
    let zero: extern "C" fn() -> u64 = unsafe { std::mem::transmute(zero_executable.as_ptr()) };
    assert_eq!(zero(), 0);
    assert_eq!(last_error(), "no error");

    // A successful interpreter execution may legitimately return the same
    // `u64::MAX` sentinel; only getError distinguishes it from a fault.
    let sub_code = [0xcb01_0000u32, 0xd65f_03c0]; // sub x0, x0, x1; ret
    let sub_bytes: Vec<u8> = sub_code
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    let sub_plan = std::sync::Arc::new(ReferenceInterpreter::compile(&sub_bytes).unwrap());
    let (sub_executable, _sub_plan) = create_trampoline(sub_plan).unwrap();
    // SAFETY: the trampoline takes six u64 arguments and returns a u64.
    let sub: extern "C" fn(u64, u64) -> u64 =
        unsafe { std::mem::transmute(sub_executable.as_ptr()) };
    assert_eq!(sub(0, 1), u64::MAX, "wrapping 64-bit subtraction");
    assert_eq!(last_error(), "no error");
}

#[test]
#[cfg(target_arch = "x86_64")]
fn translated_trampoline_reports_guest_context_fault() {
    let code = [0xf940_0020u32, 0xd65f_03c0]; // ldr x0, [x1]; ret
    let bytes: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
    let block = TranslatorBackend::new()
        .translate(&TranslationRequest {
            code: &bytes,
            guest_address: 0,
        })
        .unwrap();
    let executable = create_translated_trampoline(block.code().unwrap()).unwrap();
    // SAFETY: the trampoline takes guest X0/X1 and returns guest X0 in RAX.
    let load: extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(executable.as_ptr()) };

    assert_eq!(load(0, 0x1000), u64::MAX);
    let error = last_error();
    assert!(
        error.contains("fault"),
        "error should name the translated guest fault: {error}"
    );
    assert!(
        error.contains("memory"),
        "error should name the guest memory fault: {error}"
    );
}
