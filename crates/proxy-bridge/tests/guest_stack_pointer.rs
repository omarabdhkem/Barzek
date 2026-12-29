//! Step 2 of the repair plan, at the place the defect lived: the translated
//! path's entry stub.
//!
//! The stub builds the `GuestContext` a translated block reads. It used to zero
//! the guest stack pointer, so a guest function that saved anything faulted on
//! its first frame access while the interpreter ran the same function happily -
//! a divergence between the backends, which is the one thing this project does
//! not allow. These two tests go through the exported `NativeBridgeItf`
//! callbacks, because that is the path a phone takes.

use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;

use proxy_bridge::abi::{NativeBridgeCallbacks, native_bridge_itf};
use translation_core::GuestMemory;

type Guest2 = extern "C" fn(u64, u64) -> u64;

fn error_text(itf: &NativeBridgeCallbacks) -> String {
    let get_error = itf.get_error.expect("getError is part of the v3 interface");
    // SAFETY: getError returns a live thread-local NUL-terminated string.
    unsafe { CStr::from_ptr(get_error()) }
        .to_string_lossy()
        .into_owned()
}

/// Load the executable fixture and return a trampoline for one of its functions.
fn trampoline(
    itf: &NativeBridgeCallbacks,
    directory: &tempfile::TempDir,
    function: &str,
) -> Guest2 {
    let path = directory.path().join("libbarzek_images.so");
    std::fs::write(&path, translation_core::guest::images::image()).expect("write the fixture");
    let path_c = CString::new(path.as_os_str().as_bytes()).expect("a NUL-free path");

    let initialize = itf.initialize.expect("initialize is part of the interface");
    let instruction_set = CString::new("arm64").expect("a NUL-free set name");
    // SAFETY: null runtime callbacks and private directory are accepted, and the
    // instruction set is a valid C string.
    assert!(unsafe { initialize(std::ptr::null(), std::ptr::null(), instruction_set.as_ptr()) });

    let load_library = itf
        .load_library
        .expect("loadLibrary is part of the interface");
    // SAFETY: `path_c` is a valid NUL-terminated path and flags are ignored.
    let handle = unsafe { load_library(path_c.as_ptr(), 0) };
    assert!(!handle.is_null(), "loadLibrary failed: {}", error_text(itf));

    let get_trampoline = itf
        .get_trampoline
        .expect("getTrampoline is part of the interface");
    let name = CString::new(function).expect("a NUL-free name");
    let shorty = CString::new("JJ").expect("a NUL-free shorty");
    // SAFETY: the handle came from loadLibrary and the strings are valid.
    let entry = unsafe { get_trampoline(handle, name.as_ptr(), shorty.as_ptr(), 2) };
    assert!(
        !entry.is_null(),
        "getTrampoline({function}) failed: {}",
        error_text(itf)
    );
    // SAFETY: the trampoline is an `extern "C" fn(u64, u64) -> u64` stub the
    // bridge built for this function.
    unsafe { std::mem::transmute(entry) }
}

#[test]
fn the_guest_enters_with_the_stack_pointer_its_memory_region_has() {
    // SAFETY: the C-defined interface object is initialized at load time and only
    // read here.
    let itf = unsafe { &*native_bridge_itf() };
    let directory = tempfile::tempdir().expect("a temporary directory");
    let sp_probe = trampoline(itf, &directory, "sp_probe");
    let sp = sp_probe(0, 0);
    let expected = GuestMemory::new().expect("guest memory").stack_pointer();
    assert_ne!(expected, 0, "the engine's own stack pointer is not zero");
    assert_eq!(
        sp, expected,
        "the guest's sp at entry is the memory region's pointer, not a zero"
    );
    assert_eq!(error_text(itf), "no error");
}

#[test]
fn a_function_that_saves_its_argument_on_the_stack_returns_it() {
    // SAFETY: as above.
    let itf = unsafe { &*native_bridge_itf() };
    let directory = tempfile::tempdir().expect("a temporary directory");
    let round_trip = trampoline(itf, &directory, "stack_round_trip");
    assert_eq!(
        round_trip(5, 0),
        5,
        "the argument comes back out of the guest's own frame: {}",
        error_text(itf)
    );
    assert_eq!(error_text(itf), "no error");
}
