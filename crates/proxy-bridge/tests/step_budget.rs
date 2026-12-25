//! The translated path charges guest steps against `MAX_EXECUTION_STEPS`.
//!
//! Both tests here run a guest function that never returns. A regression makes
//! the call spin forever, so every call runs on its own thread and the test
//! fails on a timeout: a red job that says "did not terminate" is worth more
//! than a job the runner has to kill.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::sync::mpsc;
use std::time::Duration;

use proxy_bridge::{abi_bridge::create_trampoline, elf::LoadedLibrary};
use translation_core::{
    InterpreterBackend, MAX_EXECUTION_STEPS, TranslationBackend, TranslationRequest,
};

mod common;

use common::{bridge, last_error, synthetic_library};

/// `b .` - a guest function that branches to itself and never returns.
const SPIN: &[u32] = &[0x1400_0000];

/// How long a call that is supposed to stop may take before the test fails.
const BOUND: Duration = Duration::from_secs(30);

/// Run `call` on its own thread and fail loudly if it never comes back.
fn bounded<T: Send + 'static>(what: &str, call: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(call());
    });
    match receiver.recv_timeout(BOUND) {
        Ok(value) => value,
        Err(_) => panic!("{what} did not terminate within {BOUND:?}"),
    }
}

/// Load the spinning fixture and return the path and the entry trampoline.
fn loaded_spin() -> (tempfile::TempDir, *mut std::ffi::c_void) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("libstep_budget.so");
    std::fs::write(&path, synthetic_library(&[("spin", SPIN)])).unwrap();
    let path_c = CString::new(path.as_os_str().as_bytes()).unwrap();
    let cache_dir = CString::new(directory.path().join("cache").as_os_str().as_bytes()).unwrap();

    let itf = bridge();
    let instruction_set = CString::new("arm64").unwrap();
    // SAFETY: null runtime callbacks are accepted and both strings are valid.
    assert!(unsafe {
        itf.initialize.unwrap()(
            std::ptr::null(),
            cache_dir.as_ptr(),
            instruction_set.as_ptr(),
        )
    });
    // SAFETY: the path is a live NUL-terminated string.
    let handle = unsafe { itf.load_library.unwrap()(path_c.as_ptr(), 0) };
    assert!(!handle.is_null(), "loadLibrary failed: {}", last_error(itf));

    let name = CString::new("spin").unwrap();
    let shorty = CString::new("J").unwrap();
    // SAFETY: the handle is live and both strings are valid; the entry takes no
    // arguments and returns a u64.
    let trampoline = unsafe {
        itf.get_trampoline.unwrap()(
            handle,
            name.as_ptr(),
            shorty.as_ptr(),
            shorty.as_bytes().len() as u32,
        )
    };
    assert!(
        !trampoline.is_null(),
        "getTrampoline failed: {}",
        last_error(itf)
    );
    (directory, trampoline)
}

#[test]
fn translated_infinite_loop_stops_at_the_step_budget() {
    let (_directory, trampoline) = loaded_spin();
    let itf = bridge();
    // SAFETY: the trampoline takes no arguments and returns guest X0 as u64.
    let spin: unsafe extern "C" fn() -> u64 = unsafe { std::mem::transmute(trampoline) };

    let (result, error) = bounded("the translated infinite loop", move || {
        // SAFETY: the trampoline has no arguments to marshal.
        let result = unsafe { spin() };
        (result, last_error(itf))
    });

    assert_eq!(result, u64::MAX, "an exhausted budget must report u64::MAX");
    assert!(
        error.contains("ARM64 execution exceeded max_steps=1000000"),
        "the error must name the budget, got `{error}`"
    );
}

#[test]
fn interpreter_and_translator_agree_on_an_exhausted_budget() {
    let (directory, trampoline) = loaded_spin();
    let itf = bridge();
    let path = directory.path().join("libstep_budget.so");
    let library = LoadedLibrary::load(&path).unwrap();
    let symbol = library.symbol("spin").unwrap();
    let code = library.code_for(&symbol).unwrap();
    let request = TranslationRequest {
        code,
        guest_address: symbol.address,
    };
    let interpreted_block = InterpreterBackend::new().translate(&request).unwrap();
    let plan = interpreted_block
        .execution_plan()
        .expect("InterpreterBackend must return a reference execution plan")
        .clone();
    let (interpreted, _plan) = create_trampoline(plan).unwrap();

    // SAFETY: both trampolines take no arguments and return guest X0 as u64.
    let translated_entry: unsafe extern "C" fn() -> u64 =
        unsafe { std::mem::transmute(trampoline) };
    // SAFETY: create_trampoline uses the same System V argument/return ABI.
    let interpreted_entry: unsafe extern "C" fn() -> u64 =
        unsafe { std::mem::transmute(interpreted.as_ptr()) };

    let (translated, translated_error) = bounded("the translated infinite loop", move || {
        // SAFETY: the trampoline has no arguments to marshal.
        let result = unsafe { translated_entry() };
        (result, last_error(itf))
    });
    let (interpreted_result, interpreted_error) =
        bounded("the interpreted infinite loop", move || {
            // SAFETY: the trampoline has no arguments to marshal.
            let result = unsafe { interpreted_entry() };
            (result, last_error(itf))
        });

    assert_eq!(translated, u64::MAX);
    assert_eq!(interpreted_result, u64::MAX);
    assert_eq!(
        translated_error, interpreted_error,
        "both paths must report exhaustion with the same error"
    );
    assert!(translated_error.contains(&format!("max_steps={MAX_EXECUTION_STEPS}")));
}
