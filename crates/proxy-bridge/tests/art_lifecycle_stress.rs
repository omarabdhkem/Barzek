//! Multi-threaded stress of the ART `libnativebridge` lifecycle.
//!
//! Simulates the sequence Android's runtime performs on the bridge
//! (`initialize` -> `loadLibrary` -> `getTrampoline` -> `getError` ->
//! `unloadLibrary`) across 16 concurrent threads and checks:
//!
//! - thread safety: handles are unique, trampolines are stable per
//!   `(handle, symbol)`, and `getError` is thread-local;
//! - W^X integrity: trampoline mappings are read/execute and never writable,
//!   while guest ELF images are writable data and never executable;
//! - data-race freedom under contention: every translated function returns
//!   the expected value while all threads hammer the shared bridge state.
//!
//! For a sanitizer-backed run see `docs/TESTING.md` (ThreadSanitizer is a
//! nightly-only Rust feature and is not required for this test).

mod common;

use std::collections::HashSet;
use std::ffi::{CString, c_void};
use std::os::unix::ffi::OsStrExt;
use std::sync::{Arc, Barrier};
use std::thread;

use proxy_bridge::elf::LoadedLibrary;

const THREADS: usize = 16;
const ROUNDS: usize = 16;

#[test]
fn sixteen_threads_run_independent_lifecycles() {
    let Some(fixture) = common::aarch64_fixture() else {
        return;
    };
    let itf = common::bridge();
    let initialize = itf.initialize.expect("initialize is part of v1");
    let load_library = itf.load_library.expect("loadLibrary is part of v1");
    let get_trampoline = itf.get_trampoline.expect("getTrampoline is part of v1");
    let unload_library = itf.unload_library.expect("unloadLibrary is part of v3");

    let instruction_set = CString::new("arm64").unwrap();
    // SAFETY: null runtime callbacks/private dir are accepted, and the
    // instruction set is a valid NUL-terminated string.
    assert!(unsafe { initialize(std::ptr::null(), std::ptr::null(), instruction_set.as_ptr()) });

    let path = Arc::new(CString::new(fixture.path.as_os_str().as_bytes()).unwrap());
    let barrier = Arc::new(Barrier::new(THREADS));

    let mut workers = Vec::with_capacity(THREADS);
    for thread_index in 0..THREADS {
        let path = Arc::clone(&path);
        let barrier = Arc::clone(&barrier);
        workers.push(thread::spawn(move || {
            let add = CString::new("add").unwrap();
            let shorty = CString::new("JJJ").unwrap();
            let mut records = Vec::with_capacity(ROUNDS);
            barrier.wait();

            for round in 0..ROUNDS {
                // SAFETY: `path` is a valid NUL-terminated path; the flag is
                // ignored. Every handle is unloaded exactly once below.
                let handle = unsafe { load_library(path.as_ptr(), 0) };
                assert!(
                    !handle.is_null(),
                    "thread {thread_index} round {round}: {}",
                    common::last_error(itf)
                );

                // SAFETY: the handle came from loadLibrary and the strings
                // are valid and outlive the call.
                let trampoline =
                    unsafe { get_trampoline(handle, add.as_ptr(), shorty.as_ptr(), 3) };
                assert!(
                    !trampoline.is_null(),
                    "thread {thread_index} round {round}: {}",
                    common::last_error(itf)
                );

                // SAFETY: the reference backend emits System V ABI code for
                // two u64 arguments with the result in RAX. The trampoline is
                // retained by the bridge for the process lifetime.
                let function: extern "C" fn(u64, u64) -> u64 =
                    unsafe { std::mem::transmute(trampoline) };
                assert_eq!(
                    function(thread_index as u64, round as u64),
                    thread_index as u64 + round as u64
                );

                // SAFETY: same valid arguments as above.
                let again = unsafe { get_trampoline(handle, add.as_ptr(), shorty.as_ptr(), 3) };
                assert_eq!(
                    again, trampoline,
                    "trampoline cache changed under contention"
                );

                // Force a thread-local error and read it back. Another thread
                // must never observe (or overwrite) this thread's message.
                let marker = format!("missing_{thread_index}_{round}");
                let missing = CString::new(marker.clone()).unwrap();
                // SAFETY: same valid arguments as above; the symbol does not exist.
                let failed =
                    unsafe { get_trampoline(handle, missing.as_ptr(), shorty.as_ptr(), 3) };
                assert!(failed.is_null());
                let error = common::last_error(itf);
                assert!(
                    error.contains(&marker),
                    "thread {thread_index} round {round}: getError leaked `{error}`"
                );

                // SAFETY: the handle is owned by this thread and is unloaded
                // exactly once.
                assert_eq!(unsafe { unload_library(handle) }, 0);
                records.push((handle as usize, trampoline as usize));
            }
            records
        }));
    }

    let mut handles = HashSet::new();
    let mut trampolines = HashSet::new();
    for worker in workers {
        for (handle, trampoline) in worker.join().expect("stress worker must not panic") {
            assert!(
                handles.insert(handle),
                "library handle {handle:#x} was reused"
            );
            assert!(
                trampolines.insert(trampoline),
                "trampoline {trampoline:#x} was reused"
            );
        }
    }
    assert_eq!(handles.len(), THREADS * ROUNDS);
    assert_eq!(trampolines.len(), THREADS * ROUNDS);
}

#[test]
fn shared_handle_trampolines_stay_stable_and_w_xor_x_under_contention() {
    let Some(fixture) = common::aarch64_fixture() else {
        return;
    };
    let itf = common::bridge();
    let initialize = itf.initialize.expect("initialize is part of v1");
    let load_library = itf.load_library.expect("loadLibrary is part of v1");
    let get_trampoline = itf.get_trampoline.expect("getTrampoline is part of v1");
    let unload_library = itf.unload_library.expect("unloadLibrary is part of v3");

    let instruction_set = CString::new("arm64").unwrap();
    // SAFETY: null runtime callbacks/private dir are accepted, and the
    // instruction set is a valid NUL-terminated string.
    assert!(unsafe { initialize(std::ptr::null(), std::ptr::null(), instruction_set.as_ptr()) });

    let path = CString::new(fixture.path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `path` is a valid NUL-terminated path; the handle is unloaded
    // after every worker has joined.
    let handle = unsafe { load_library(path.as_ptr(), 0) };
    assert!(!handle.is_null(), "{}", common::last_error(itf));

    let add = CString::new("add").unwrap();
    let shorty = CString::new("JJJ").unwrap();
    // SAFETY: the handle is live and the strings are valid.
    let expected = unsafe { get_trampoline(handle, add.as_ptr(), shorty.as_ptr(), 3) };
    assert!(!expected.is_null(), "{}", common::last_error(itf));
    let expected_address = expected as usize;

    // W^X: translated code is readable and executable, never writable.
    let permissions =
        common::mapping_permissions(expected_address).expect("trampoline must be mapped");
    assert!(
        permissions.starts_with("r-x"),
        "trampoline must be read/execute, got {permissions}"
    );
    assert!(
        !permissions.contains('w'),
        "trampoline must never be writable, got {permissions}"
    );

    // The guest image itself is data: writable, never executable.
    let library = LoadedLibrary::load(&fixture.path).unwrap();
    // The permissions are a property of the host buffer the image lives in, not of
    // the address the guest sees: since the loader started reserving a guest
    // window for each object, `base()` is a guest address that is not mapped on
    // the host at all. Asking `/proc/self/maps` about it would answer about
    // nothing, so this asks about `host_image_address()` - the same property, at
    // the address that holds the bytes.
    let image_permissions = common::mapping_permissions(library.host_image_address() as usize)
        .expect("guest image must be mapped");
    assert!(
        image_permissions.starts_with("rw"),
        "guest image must be writable data, got {image_permissions}"
    );
    assert!(
        !image_permissions.contains('x'),
        "guest image must never be executable, got {image_permissions}"
    );

    let barrier = Arc::new(Barrier::new(THREADS));
    let mut workers = Vec::with_capacity(THREADS);
    for thread_index in 0..THREADS {
        let barrier = Arc::clone(&barrier);
        let add = add.clone();
        let shorty = shorty.clone();
        let handle = handle as usize;
        workers.push(thread::spawn(move || {
            barrier.wait();
            for round in 0..ROUNDS {
                // SAFETY: the handle is a live shared handle, the strings are
                // valid, and the trampoline mapping is immutable.
                let trampoline = unsafe {
                    get_trampoline(handle as *mut c_void, add.as_ptr(), shorty.as_ptr(), 3)
                };
                assert_eq!(trampoline as usize, expected_address);
                // SAFETY: same System V ABI contract as above; concurrent
                // calls only read the sealed code.
                let function: extern "C" fn(u64, u64) -> u64 =
                    unsafe { std::mem::transmute(trampoline) };
                assert_eq!(
                    function(thread_index as u64, round as u64),
                    thread_index as u64 + round as u64
                );
            }
        }));
    }
    for worker in workers {
        worker.join().expect("stress worker must not panic");
    }

    // SAFETY: every worker joined, so the handle is no longer in use.
    assert_eq!(unsafe { unload_library(handle) }, 0);
}
