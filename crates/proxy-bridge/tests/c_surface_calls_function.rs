//! Step 6, through the surface the review was talking about.
//!
//! The external review's finding was that `CodeMap` never reached the Android
//! path. This test goes through the exported `NativeBridgeItf` callbacks - the
//! same ones the Android side calls - loads the fixture image, asks for a
//! trampoline for `calls_add`, and calls it. `calls_add` is `str x30, [sp,
//! #-16]!; bl add; ldr x30, [sp], #16; ret`, so 42 is only possible if the `bl`
//! reached `add` through the map and came back.
//!
//! Red before the fix: `getTrampoline` sealed one block from the symbol's own
//! bytes, and the translator refused the function outright with
//! `invalid ARM64 branch target 0xffffffffffffffd0`, so the call returned null
//! and `getError` said why. A map entry nothing on this path used would have
//! left that red in place, which is why the fix is the stub and not the entry.

use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;

use proxy_bridge::abi::native_bridge_itf;
use translation_core::guest::images;

fn error_text(get_error: unsafe extern "C" fn() -> *const std::ffi::c_char) -> String {
    // SAFETY: getError returns a live thread-local NUL-terminated string.
    unsafe { CStr::from_ptr(get_error()) }
        .to_string_lossy()
        .into_owned()
}

#[test]
fn get_trampoline_serves_a_function_that_calls_another() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("libbarzek_images.so");
    std::fs::write(&path, images::image()).expect("write the fixture");
    let path_c = CString::new(path.as_os_str().as_bytes()).expect("a path without NUL");

    // SAFETY: the C-defined interface object is initialized at load time and
    // only read here.
    let itf = unsafe { &*native_bridge_itf() };
    let get_error = itf.get_error.expect("getError is part of the interface");

    let initialize = itf.initialize.expect("initialize is part of the interface");
    let instruction_set = CString::new("arm64").expect("no NUL");
    // SAFETY: null runtime callbacks and private dir are accepted; the
    // instruction set is a valid C string.
    assert!(unsafe { initialize(std::ptr::null(), std::ptr::null(), instruction_set.as_ptr()) });

    let load_library = itf
        .load_library
        .expect("loadLibrary is part of the interface");
    // SAFETY: `path_c` is a valid NUL-terminated path; flags are ignored.
    let handle = unsafe { load_library(path_c.as_ptr(), 0) };
    assert!(
        !handle.is_null(),
        "loadLibrary failed: {}",
        error_text(get_error)
    );

    let get_trampoline = itf
        .get_trampoline
        .expect("getTrampoline is part of the interface");
    let name = CString::new("calls_add").expect("no NUL");
    let shorty = CString::new("JJJ").expect("no NUL");
    // SAFETY: the handle came from loadLibrary and the strings are valid.
    let trampoline = unsafe { get_trampoline(handle, name.as_ptr(), shorty.as_ptr(), 3) };
    assert!(
        !trampoline.is_null(),
        "getTrampoline(calls_add) failed: {}",
        error_text(get_error)
    );

    // SAFETY: the trampoline follows the System V ABI and returns guest X0.
    let calls_add: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(trampoline) };
    let answer = calls_add(20, 22, 0, 0, 0, 0);
    assert_eq!(
        answer,
        42,
        "calls_add(20, 22) through getTrampoline: {}",
        error_text(get_error)
    );
}
