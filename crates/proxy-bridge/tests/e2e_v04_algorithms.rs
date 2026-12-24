//! End-to-end tests for bounded ARM64 control flow, memory, and ABI bridging.
//!
//! These fixtures select [`InterpreterBackend`] for direct interpreter
//! coverage and exercise the NativeBridge translator/interpreter fallback.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_void};
use std::os::unix::ffi::OsStrExt;

use proxy_bridge::{abi::native_bridge_itf, abi_bridge::create_trampoline, elf::LoadedLibrary};
use translation_core::{InterpreterBackend, TranslationBackend, TranslationRequest};

mod common;

use common::synthetic_library;

const ARRAY_ADDRESS: u64 = 0x1000;

const FIBONACCI: &[u32] = &[
    0xd280_0001, // movz x1, #0
    0xd280_0022, // movz x2, #1
    0xd280_0003, // movz x3, #0
    0xd280_0025, // movz x5, #1
    0xeb03_001f, // cmp x0, x3
    0x5400_00c0, // b.eq +0x18
    0x8b02_0024, // add x4, x1, x2
    0xaa02_03e1, // mov x1, x2
    0xaa04_03e2, // mov x2, x4
    0xcb05_0000, // sub x0, x0, x5
    0x17ff_fffa, // b -0x18
    0xaa01_03e0, // mov x0, x1
    0xd65f_03c0, // ret
];

const ARRAY_SUM: &[u32] = &[
    0xd280_0003, // movz x3, #0
    0xd280_0025, // movz x5, #1
    0xb400_00a1, // cbz x1, +0x14
    0xf840_8402, // ldr x2, [x0], #8
    0x8b02_0063, // add x3, x3, x2
    0xcb05_0021, // sub x1, x1, x5
    0xb5ff_ffa1, // cbnz x1, -0x0c
    0xaa03_03e0, // mov x0, x3
    0xd65f_03c0, // ret
];

const HASH_MIX: &[u32] = &[
    0xd293_c6e1, // movz x1, #0x9e37
    0xca01_0000, // eor x0, x0, x1
    0xd280_01a4, // movz x4, #13
    0x9ac4_2000, // lsl x0, x0, x4
    0xd28f_fd62, // movz x2, #0x7feb
    0xca02_0000, // eor x0, x0, x2
    0xd280_00e4, // movz x4, #7
    0x9ac4_2400, // lsr x0, x0, x4
    0xd280_1fe3, // movz x3, #0xff
    0x8a03_0000, // and x0, x0, x3
    0xd65f_03c0, // ret
];

const STACK_FRAME: &[u32] = &[
    0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
    0x9100_03fd, // add x29, sp, #0
    0xd280_0540, // movz x0, #42
    0xa8c1_7bfd, // ldp x29, x30, [sp], #16
    0xd65f_03c0, // ret
];

const NESTED_CALL: &[u32] = &[
    0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
    0x9400_0003, // bl +12
    0xa8c1_7bfd, // ldp x29, x30, [sp], #16
    0xd65f_03c0, // ret
    0xd280_0f60, // movz x0, #123
    0xd65f_03c0, // ret
];

const MEMORY_COPY: &[u32] = &[
    0xf940_0422, // ldr x2, [x1, #8]
    0xf900_0822, // str x2, [x1, #16]
    0xaa02_03e0, // mov x0, x2
    0xd65f_03c0, // ret
];

const SUM_SIX: &[u32] = &[
    0x8b01_0000, // add x0, x0, x1
    0x8b02_0000, // add x0, x0, x2
    0x8b03_0000, // add x0, x0, x3
    0x8b04_0000, // add x0, x0, x4
    0x8b05_0000, // add x0, x0, x5
    0xd65f_03c0, // ret
];

#[test]
fn native_bridge_executes_real_arm64_algorithm_fixtures() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("libv04_algorithms.so");
    let functions = [
        ("fibonacci", FIBONACCI),
        ("array_sum", ARRAY_SUM),
        ("hash_mix", HASH_MIX),
        ("stack_frame", STACK_FRAME),
        ("nested_call", NESTED_CALL),
        ("memory_copy", MEMORY_COPY),
        ("sum_six", SUM_SIX),
    ];
    std::fs::write(&path, synthetic_library(&functions)).unwrap();

    let library = LoadedLibrary::load(&path).unwrap();
    let backend = InterpreterBackend::new();
    let mut trampolines = HashMap::new();
    // Keep the sealed executable mappings and their execution plans alive
    // for the duration of the test.
    let mut _kept = Vec::new();
    for (symbol_name, _) in functions {
        let symbol = library.symbol(symbol_name).unwrap();
        let code = library.code_for(&symbol).unwrap();
        let block = backend
            .translate(&TranslationRequest {
                code,
                guest_address: symbol.address,
            })
            .unwrap();
        let plan = block
            .execution_plan()
            .expect("the interpreter backend returns an execution plan")
            .clone();
        let (executable, plan) = create_trampoline(plan).unwrap();
        trampolines.insert(symbol_name, executable.as_ptr() as usize);
        _kept.push((executable, plan));
    }

    let trampoline = |symbol: &str| -> *mut c_void {
        *trampolines
            .get(symbol)
            .unwrap_or_else(|| panic!("missing trampoline for {symbol}")) as *mut c_void
    };

    // SAFETY: the fixture uses one u64 input and returns a u64 in X0/RAX.
    let fibonacci: extern "C" fn(u64) -> u64 =
        unsafe { std::mem::transmute(trampoline("fibonacci")) };
    for (n, expected) in [
        (0, 0),
        (1, 1),
        (2, 1),
        (5, 5),
        (10, 55),
        (20, 6765),
        (50, 12_586_269_025),
    ] {
        assert_eq!(fibonacci(n), reference_fibonacci(n));
        assert_eq!(fibonacci(n), expected);
    }

    // SAFETY: the fixture takes a guest virtual address and element count.
    let array_sum: extern "C" fn(u64, u64) -> u64 =
        unsafe { std::mem::transmute(trampoline("array_sum")) };
    for values in [&[][..], &[42][..], &[1, 2, 3, 4][..], &[u64::MAX, 1, 0][..]] {
        let actual = array_sum(ARRAY_ADDRESS, values.len() as u64);
        if values.is_empty() {
            assert_eq!(actual, reference_array_sum(values));
            assert_eq!(last_error(), "no error");
        } else {
            assert_eq!(actual, u64::MAX);
            let error = last_error();
            assert!(
                error.contains("execution fault"),
                "unexpected error: {error}"
            );
            assert!(
                error.contains("out of bounds"),
                "error should name the unmapped guest address: {error}"
            );
        }
    }

    // SAFETY: the fixture takes and returns one integer argument.
    let hash_mix: extern "C" fn(u64) -> u64 =
        unsafe { std::mem::transmute(trampoline("hash_mix")) };
    for input in [0, 1, 42, 0xdead_beef, u64::MAX] {
        assert_eq!(hash_mix(input), reference_hash_mix(input));
    }

    // SAFETY: both fixtures take no arguments and return one u64.
    let stack_frame: extern "C" fn() -> u64 =
        unsafe { std::mem::transmute(trampoline("stack_frame")) };
    let nested_call: extern "C" fn() -> u64 =
        unsafe { std::mem::transmute(trampoline("nested_call")) };
    assert_eq!(stack_frame(), 42);
    assert_eq!(nested_call(), 123);

    // SAFETY: the fixture takes a guest address and returns the loaded value.
    let memory_copy: extern "C" fn(u64, u64) -> u64 =
        unsafe { std::mem::transmute(trampoline("memory_copy")) };
    assert_eq!(memory_copy(0, ARRAY_ADDRESS), u64::MAX);
    let error = last_error();
    assert!(
        error.contains("execution fault"),
        "unexpected error: {error}"
    );
    assert!(
        error.contains("out of bounds"),
        "error should name the unmapped guest address: {error}"
    );

    // SAFETY: the fixture accepts exactly six u64 arguments and returns a u64.
    let sum_six: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(trampoline("sum_six")) };
    assert_eq!(sum_six(1, 2, 3, 4, 5, 6), 21);
}

#[test]
fn native_bridge_trampoline_runs_fibonacci_with_interpreter_fallback() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("libv04_fibonacci.so");
    let functions = [("fibonacci", FIBONACCI)];
    std::fs::write(&path, synthetic_library(&functions)).unwrap();
    let path_c = CString::new(path.as_os_str().as_bytes()).unwrap();

    // SAFETY: the C interface object is initialized once and is read-only.
    let itf = unsafe { &*native_bridge_itf() };
    let instruction_set = CString::new("arm64").unwrap();
    // SAFETY: all pointers are valid C strings or explicitly accepted nulls.
    assert!(unsafe {
        itf.initialize.unwrap()(std::ptr::null(), std::ptr::null(), instruction_set.as_ptr())
    });
    // SAFETY: the path is a live NUL-terminated string for this call.
    let handle = unsafe { itf.load_library.unwrap()(path_c.as_ptr(), 0) };
    assert!(!handle.is_null());

    let name = CString::new("fibonacci").unwrap();
    let shorty = CString::new("JJ").unwrap();
    // SAFETY: the handle was returned by loadLibrary and both strings remain
    // alive for the call.
    let trampoline =
        unsafe { itf.get_trampoline.unwrap()(handle, name.as_ptr(), shorty.as_ptr(), 2) };
    assert!(
        !trampoline.is_null(),
        "fibonacci trampoline must be created"
    );

    // SAFETY: fibonacci takes and returns one u64, and the bridge keeps its
    // executable trampoline alive for the process lifetime.
    let fibonacci: extern "C" fn(u64) -> u64 = unsafe { std::mem::transmute(trampoline) };
    for n in [0, 1, 2, 10, 20] {
        assert_eq!(fibonacci(n), reference_fibonacci(n));
    }

    let missing = CString::new("missing").unwrap();
    // SAFETY: the handle and both NUL-terminated strings remain valid.
    assert!(
        unsafe { itf.get_trampoline.unwrap()(handle, missing.as_ptr(), shorty.as_ptr(), 2) }
            .is_null()
    );

    // SAFETY: the handle was returned by loadLibrary and is unloaded once.
    assert_eq!(unsafe { itf.unload_library.unwrap()(handle) }, 0);
}

fn last_error() -> String {
    // SAFETY: getError returns a live thread-local NUL-terminated string.
    unsafe { CStr::from_ptr(native_bridge_itf().as_ref().unwrap().get_error.unwrap()()) }
        .to_string_lossy()
        .into_owned()
}

fn reference_fibonacci(n: u64) -> u64 {
    let (mut current, mut next) = (0u64, 1u64);
    for _ in 0..n {
        (current, next) = (next, current.wrapping_add(next));
    }
    current
}

fn reference_array_sum(values: &[u64]) -> u64 {
    values.iter().fold(0, |sum, value| sum.wrapping_add(*value))
}

fn reference_hash_mix(value: u64) -> u64 {
    let mut value = value ^ 0x9e37;
    value = value.wrapping_shl(13);
    value ^= 0x7feb;
    value = value.wrapping_shr(7);
    value & 0xff
}
