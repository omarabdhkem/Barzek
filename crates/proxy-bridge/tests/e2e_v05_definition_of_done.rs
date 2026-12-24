//! v0.5 definition-of-done: load a synthetic ARM64 ELF through NativeBridge,
//! execute its translated trampoline and compare it with the interpreter.

use std::ffi::CString;
use std::hint::black_box;
use std::os::unix::ffi::OsStrExt;
use std::time::{Duration, Instant};

use proxy_bridge::{abi_bridge::create_trampoline, elf::LoadedLibrary};
use translation_core::{
    InterpreterBackend, TranslationBackend, TranslationRequest, TranslatorBackend,
};

mod common;

use common::{bridge, last_error, synthetic_library};

const ITERATIONS: u64 = 256;
const MEMORY_ADDRESS: u64 = 0x7fff_0000_0000 - 8;
const CALLS_PER_SAMPLE: usize = 1_000;
const SAMPLE_COUNT: usize = 9;

// The ELF exports only this entry symbol; its size includes the local callee
// so BL remains within the translator's bounded function body.
const LOOP_AND_CALL: &[u32] = &[
    0xaa1e_03e7, // mov x7, x30: preserve the entry link register
    0xd280_0006, // movz x6, #0
    0xd280_0024, // movz x4, #1
    0xf900_0022, // str x2, [x1]
    0xf940_0025, // ldr x5, [x1]
    0xeb00_00df, // loop: cmp x6, x0
    0x5400_0100, // b.eq done
    0xf100_28bf, // cmp x5, #10
    0x5400_0063, // b.lo increment
    0xcb04_00a5, // sub x5, x5, x4
    0x1400_0002, // b step
    0x8b04_00a5, // increment: add x5, x5, x4
    0x8b04_00c6, // step: add x6, x6, x4
    0x17ff_fff8, // b loop
    0xf900_0025, // done: str x5, [x1]
    0xaa05_03e0, // mov x0, x5
    0x9400_0003, // bl nested_increment
    0xaa07_03fe, // mov x30, x7: restore the entry link register
    0xd65f_03c0, // ret
    0x8b04_0000, // nested_increment: add x0, x0, x4
    0xd65f_03c0, // ret
];

#[test]
fn native_bridge_v05_definition_of_done() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("libv05_definition_of_done.so");
    let image = synthetic_library(&[("definition_of_done", LOOP_AND_CALL)]);
    std::fs::write(&path, image).unwrap();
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
    assert!(unsafe { itf.is_supported.unwrap()(path_c.as_ptr()) });
    // SAFETY: the path is valid and flags are ignored by the bridge.
    let handle = unsafe { itf.load_library.unwrap()(path_c.as_ptr(), 0) };
    assert!(!handle.is_null(), "loadLibrary failed: {}", last_error(itf));

    let entry_name = CString::new("definition_of_done").unwrap();
    let shorty = CString::new("JJJJ").unwrap();
    // SAFETY: the handle is live and both strings are valid; the entry takes
    // three u64 arguments and returns a u64.
    let translated_entry = unsafe {
        itf.get_trampoline.unwrap()(
            handle,
            entry_name.as_ptr(),
            shorty.as_ptr(),
            shorty.as_bytes().len() as u32,
        )
    };
    assert!(
        !translated_entry.is_null(),
        "translated getTrampoline failed: {}",
        last_error(itf)
    );

    let library = LoadedLibrary::load(&path).unwrap();
    let symbol = library.symbol("definition_of_done").unwrap();
    let code = library.code_for(&symbol).unwrap();
    let request = TranslationRequest {
        code,
        guest_address: symbol.address,
    };
    let translated_block = TranslatorBackend::new()
        .translate(&request)
        .expect("TranslatorBackend must lower the whole fixture");
    assert!(
        translated_block.code().is_some(),
        "the translator must produce x86_64 code, not an interpreter plan"
    );

    let interpreted_block = InterpreterBackend::new().translate(&request).unwrap();
    let plan = interpreted_block
        .execution_plan()
        .expect("InterpreterBackend must return a reference execution plan")
        .clone();
    let (interpreted_executable, _plan) = create_trampoline(plan).unwrap();

    // SAFETY: both trampolines accept (iteration_count, guest_address, seed)
    // as u64s and return guest X0 as u64.
    let translated: unsafe extern "C" fn(u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(translated_entry) };
    // SAFETY: create_trampoline uses the same System V argument/return ABI.
    let interpreted: unsafe extern "C" fn(u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(interpreted_executable.as_ptr()) };

    let arguments = (ITERATIONS, MEMORY_ADDRESS, 8);
    let expected = reference_result(arguments.0, arguments.2);
    // SAFETY: the guest address is within the per-call guest stack mapping.
    let translated_result = unsafe { translated(arguments.0, arguments.1, arguments.2) };
    assert_eq!(last_error(itf), "no error");
    // SAFETY: same valid guest arguments and trampoline contract.
    let interpreted_result = unsafe { interpreted(arguments.0, arguments.1, arguments.2) };
    assert_eq!(last_error(itf), "no error");
    assert_eq!(translated_result, interpreted_result);
    assert_eq!(translated_result, expected);

    // Warm both entry points before timing; every sample contains 1,000 guest
    // calls with 256 loop iterations, enough work to amortize timer and call
    // overhead. Compare medians of nine batches to reduce scheduler noise.
    for _ in 0..128 {
        // SAFETY: the same valid arguments are used for every call.
        assert_eq!(
            unsafe { black_box(translated)(arguments.0, arguments.1, arguments.2) },
            expected
        );
        // SAFETY: the same valid arguments are used for every call.
        assert_eq!(
            unsafe { black_box(interpreted)(arguments.0, arguments.1, arguments.2) },
            expected
        );
    }

    let mut translated_samples = Vec::with_capacity(SAMPLE_COUNT);
    let mut interpreted_samples = Vec::with_capacity(SAMPLE_COUNT);
    for _ in 0..SAMPLE_COUNT {
        translated_samples.push(time_batch(
            || {
                // SAFETY: the same valid arguments are used for every call.
                unsafe { black_box(translated)(arguments.0, arguments.1, arguments.2) }
            },
            expected,
        ));
        assert_eq!(last_error(itf), "no error");
        interpreted_samples.push(time_batch(
            || {
                // SAFETY: the same valid arguments are used for every call.
                unsafe { black_box(interpreted)(arguments.0, arguments.1, arguments.2) }
            },
            expected,
        ));
        assert_eq!(last_error(itf), "no error");
    }
    let translated_median = median(&mut translated_samples);
    let interpreted_median = median(&mut interpreted_samples);
    eprintln!(
        "v0.5 medians: translated={translated_median:?}, interpreted={interpreted_median:?} ({SAMPLE_COUNT} samples x {CALLS_PER_SAMPLE} calls)"
    );
    // Nine 1,000-call medians absorb timer noise; require a further 10%
    // improvement rather than treating a marginal scheduling win as faster.
    assert!(
        translated_median < interpreted_median.mul_f64(0.90),
        "translated path must be at least 10% faster: translated={translated_median:?}, interpreted={interpreted_median:?}"
    );

    // SAFETY: the loaded handle is owned by NativeBridge and unloaded once.
    assert_eq!(unsafe { itf.unload_library.unwrap()(handle) }, 0);
}

fn reference_result(iterations: u64, mut value: u64) -> u64 {
    for _ in 0..iterations {
        value = if value < 10 {
            value.wrapping_add(1)
        } else {
            value.wrapping_sub(1)
        };
    }
    value.wrapping_add(1)
}

fn time_batch(mut call: impl FnMut() -> u64, expected: u64) -> Duration {
    let start = Instant::now();
    for _ in 0..CALLS_PER_SAMPLE {
        assert_eq!(black_box(call()), expected);
    }
    start.elapsed()
}

fn median(samples: &mut [Duration]) -> Duration {
    samples.sort_unstable();
    samples[samples.len() / 2]
}
