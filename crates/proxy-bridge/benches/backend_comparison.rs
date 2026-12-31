//! Criterion benchmark comparing the three execution paths on one fixture.
//!
//! The fixture is `ARRAY_SUM` from
//! `crates/translation-core/tests/fixtures/arm64_algorithms.rs`: a loop with
//! `CBZ`/`CBNZ` conditionals and post-index `LDR` memory accesses. All three
//! paths receive the same workload: a 1024-element `u64` guest array filled
//! before timing with the deterministic non-zero ramp `1, 2, ..., 1024`.
//!
//! - **Interpreter**: `InterpreterBackend::translate` produces the reference
//!   interpreter plan, executed with `ReferenceInterpreter::execute` over a
//!   `GuestMemory` whose stack region holds the filled array.
//! - **Translator**: `TranslatorBackend::translate` lowers the fixture to
//!   x86_64, and the bridge's public `create_translated_trampoline` wraps it
//!   in a callable trampoline. The stub builds a `GuestContext` on its own
//!   stack frame, fills the context's memory pointer from
//!   `translated_guest_memory`, stores `X0..=X5` and the guest stack pointer,
//!   and calls the translated block appended to the same executable mapping
//!   with the context address as the block's seventh argument. That path
//!   allocates and frees a 64 KiB guest stack on every call, so the benchmark
//!   reports it as `translator-array-sum-allocating` and runs the same block a
//!   second way, through `create_translated_trampoline_with_memory`, which
//!   stores a caller-owned `GuestMemory` in the context and allocates nothing,
//!   as `translator-array-sum-caller-memory`. The two rows differ by the
//!   harness, not by the translator. The fixture's array address is guest `X0`,
//!   passed
//!   in the first System V argument; the stub saves `X0..=X5` in the stack
//!   context and reloads them into the argument registers before calling the
//!   block, which spills them into its frame and resolves each post-index
//!   `LDR` against the context's memory pointer.
//! - **Native C reference**: `backend_comparison_reference.c` implements the
//!   same array-sum algorithm. It is compiled at benchmark start into a
//!   temporary directory with the system C compiler and loaded with
//!   `libloading`; it is not a build-time dependency of the library.
//!
//! Translation and compilation happen before Criterion starts timing, and
//! setup asserts that all three paths return the same non-zero result. If no C
//! compiler is available, the benchmark fails with an explicit error instead
//! of skipping the native reference.

use std::ffi::OsString;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use criterion::Criterion;
use libloading::Library;
use proxy_bridge::abi_bridge::{
    create_translated_trampoline, create_translated_trampoline_with_memory,
};
use translation_core::{
    ExecutionPlan, GuestContext, GuestMemory, InterpreterBackend, MAX_EXECUTION_STEPS,
    TranslationBackend, TranslationRequest, TranslatorBackend,
};

#[path = "../../translation-core/tests/fixtures/arm64_algorithms.rs"]
mod arm64_algorithms;

/// Number of `u64` values in the guest array; fits inside the 64 KiB guest
/// stack region the bridge trampoline allocates for each call.
const ELEMENT_COUNT: u64 = 1024;

/// Native reference loaded from the temporary shared library.
struct NativeReference {
    _library: Library,
    array_sum: extern "C" fn(*const u64, u64) -> u64,
    _directory: tempfile::TempDir,
}

fn find_c_compiler() -> OsString {
    if let Some(compiler) = std::env::var_os("CC")
        && !compiler.is_empty()
    {
        return compiler;
    }
    for candidate in ["cc", "gcc", "clang"] {
        let available = Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success());
        if available {
            return OsString::from(candidate);
        }
    }
    panic!(
        "backend comparison requires a C compiler: set CC or make one of cc, gcc, or clang available in PATH"
    );
}

fn compile_native_reference() -> NativeReference {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("benches")
        .join("backend_comparison_reference.c");
    assert!(
        source.is_file(),
        "native C reference source is missing: {}",
        source.display()
    );
    let directory = tempfile::tempdir().expect("create temporary directory for C reference");
    let library_path: PathBuf = directory.path().join(format!(
        "libbackend_comparison_reference.{}",
        std::env::consts::DLL_EXTENSION
    ));
    let compiler = find_c_compiler();
    let output = Command::new(&compiler)
        .args(["-O2", "-std=c11", "-shared", "-fPIC"])
        .arg("-o")
        .arg(&library_path)
        .arg(&source)
        .output()
        .unwrap_or_else(|error| {
            panic!(
                "failed to invoke C compiler `{}`: {error}",
                Path::new(&compiler).display()
            )
        });
    if !output.status.success() {
        panic!(
            "C compiler `{}` failed (status {}):\n{}",
            Path::new(&compiler).display(),
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
    // SAFETY: the shared library was just compiled from the adjacent C
    // source, and the library stays alive in `NativeReference` for as long as
    // the resolved function pointer is called.
    let library = unsafe { Library::new(&library_path) }.unwrap_or_else(|error| {
        panic!(
            "failed to load native C reference library {}: {error}",
            library_path.display()
        )
    });
    // SAFETY: `array_sum_c` follows the C ABI `uint64_t (*)(const uint64_t *, uint64_t)`
    // and the library remains loaded in `library`.
    let array_sum = unsafe {
        let symbol: libloading::Symbol<'_, extern "C" fn(*const u64, u64) -> u64> = library
            .get(b"array_sum_c\0")
            .unwrap_or_else(|error| panic!("native C reference is missing array_sum_c: {error}"));
        *symbol
    };
    NativeReference {
        _library: library,
        array_sum,
        _directory: directory,
    }
}

fn ramp_values() -> Vec<u64> {
    (1..=ELEMENT_COUNT).collect()
}

fn fill_guest_array(memory: &mut GuestMemory, array_address: u64, values: &[u64]) {
    for (index, &value) in values.iter().enumerate() {
        memory
            .write_u64(array_address + index as u64 * 8, value)
            .expect("the fixture array fits inside the guest stack region");
    }
}

/// Point the translated block's `GuestContext` at `memory` for one call.
///
/// `create_translated_trampoline` appends the supplied block to the stub and
/// calls it with a stack-built `GuestContext` whose `memory` field is null.
/// The wrapper preserves the block's System V arguments and return value in
/// `rax`, substitutes `memory` only while the translated block runs, and
/// restores the stub's null pointer before returning.
fn wrap_translated_block_with_guest_memory(block: &[u8], memory: *mut GuestMemory) -> Vec<u8> {
    let memory_offset = i32::try_from(std::mem::offset_of!(GuestContext, memory))
        .expect("GuestContext's memory field offset fits in an x86_64 displacement");
    let mut code = Vec::with_capacity(block.len() + 96);

    // On entry [rsp] is the return address to the trampoline stub and
    // [rsp + 8] is the GuestContext pointer (the block's seventh argument).
    // Reserve three slots while keeping the stack 16-byte aligned: [rsp]
    // holds the inner call's seventh argument, [rsp + 8] saves the stub's
    // GuestMemory pointer, and [rsp + 16] is padding.
    code.extend_from_slice(&[0x48, 0x83, 0xec, 0x18]); // sub rsp, 0x18
    code.extend_from_slice(&[0x4c, 0x8b, 0x54, 0x24, 0x20]); // mov r10, [rsp + 0x20]
    code.extend_from_slice(&[0x4c, 0x89, 0x14, 0x24]); // mov [rsp], r10
    code.extend_from_slice(&[0x4d, 0x8b, 0x9a]); // mov r11, [r10 + memory_offset]
    code.extend_from_slice(&memory_offset.to_le_bytes());
    code.extend_from_slice(&[0x4c, 0x89, 0x5c, 0x24, 0x08]); // mov [rsp + 8], r11
    code.extend_from_slice(&[0x49, 0xbb]); // movabs r11, memory
    code.extend_from_slice(&(memory as usize as u64).to_le_bytes());
    code.extend_from_slice(&[0x4d, 0x89, 0x9a]); // mov [r10 + memory_offset], r11
    code.extend_from_slice(&memory_offset.to_le_bytes());
    let call_offset = code.len();
    code.extend_from_slice(&[0xe8, 0, 0, 0, 0]); // call rel32, patched below
    // The block returns with guest X0 in rax; restore the stub's allocation
    // using only volatile r10/r11.
    code.extend_from_slice(&[0x4c, 0x8b, 0x14, 0x24]); // mov r10, [rsp]
    code.extend_from_slice(&[0x4c, 0x8b, 0x5c, 0x24, 0x08]); // mov r11, [rsp + 8]
    code.extend_from_slice(&[0x4d, 0x89, 0x9a]); // mov [r10 + memory_offset], r11
    code.extend_from_slice(&memory_offset.to_le_bytes());
    code.extend_from_slice(&[0x48, 0x83, 0xc4, 0x18]); // add rsp, 0x18
    code.push(0xc3); // ret

    let block_offset = code.len();
    code.extend_from_slice(block);
    let displacement = i32::try_from(block_offset as i64 - (call_offset + 5) as i64)
        .expect("the translated block fits in one call displacement");
    code[call_offset + 1..call_offset + 5].copy_from_slice(&displacement.to_le_bytes());
    code
}

struct Paths {
    interpreter: Box<dyn FnMut() -> u64>,
    /// The public trampoline: it allocates a fresh `GuestMemory` on every call,
    /// so the allocation sits inside the timed path.
    translator_allocating: Box<dyn FnMut() -> u64>,
    /// The same translated block through a trampoline that runs on memory the
    /// caller owns, so no allocation is timed.
    translator_caller_memory: Box<dyn FnMut() -> u64>,
    /// The same fixture translated with one shared epilogue per block, through
    /// the same caller-memory trampoline.
    translator_caller_memory_shared_epilogue: Box<dyn FnMut() -> u64>,
    native: Box<dyn FnMut() -> u64>,
}

fn build_paths(native: &NativeReference) -> Paths {
    let code = arm64_algorithms::instruction_bytes(arm64_algorithms::ARRAY_SUM.code);
    let address_probe = GuestMemory::new().expect("create guest memory probe");
    let array_address = address_probe
        .stack_pointer()
        .checked_sub(ELEMENT_COUNT * 8)
        .expect("guest stack is large enough for the fixture array");
    let arguments = [array_address, ELEMENT_COUNT, 0, 0, 0, 0];
    let values = ramp_values();

    // Interpreter path: the reference interpreter plan on the shared input.
    let interpreter_block = InterpreterBackend::new()
        .translate(&TranslationRequest {
            code: &code,
            guest_address: 0,
        })
        .expect("InterpreterBackend compiles the array-sum fixture");
    let plan: ExecutionPlan = interpreter_block
        .execution_plan()
        .expect("InterpreterBackend returns an execution plan")
        .as_ref()
        .clone();
    let mut interpreter_memory = GuestMemory::new().expect("create interpreter guest memory");
    fill_guest_array(&mut interpreter_memory, array_address, &values);
    let interpreter_result = plan
        .execute(arguments, &mut interpreter_memory, MAX_EXECUTION_STEPS)
        .expect("interpreter executes the array-sum fixture");

    // Translator path: translate once, then execute through the bridge's
    // public translated-code trampoline with the same filled guest array.
    let translator_block = TranslatorBackend::new()
        .translate(&TranslationRequest {
            code: &code,
            guest_address: 0,
        })
        .expect("TranslatorBackend lowers the array-sum fixture");
    assert!(
        translator_block.execution_plan().is_none(),
        "TranslatorBackend must lower array-sum instead of returning an interpreted plan"
    );
    let translated = translator_block
        .code()
        .expect("TranslatorBackend returns x86_64 machine code")
        .to_vec();
    // The same fixture translated with one shared epilogue per block. Same
    // guest code, same harness, different emitted shape - so a difference
    // between these two rows is the shape and nothing else.
    let shared_block = TranslatorBackend::new()
        .translate_with_options(
            &TranslationRequest {
                code: &code,
                guest_address: 0,
            },
            translation_core::Options {
                shared_epilogue: true,
                ..translation_core::Options::default()
            },
        )
        .expect("TranslatorBackend lowers the array-sum fixture with a shared epilogue");
    let shared_translated = shared_block
        .code()
        .expect("the shared-epilogue block is machine code")
        .to_vec();
    let mut shared_memory = GuestMemory::new().expect("create shared-epilogue guest memory");
    fill_guest_array(&mut shared_memory, array_address, &values);
    let mut shared_memory = Arc::new(shared_memory);
    let shared_executable = create_translated_trampoline_with_memory(
        &shared_translated,
        Arc::get_mut(&mut shared_memory).expect("the shared memory is not shared yet"),
        0,
    )
    .expect("the bridge seals the shared-epilogue trampoline");
    // SAFETY: same signature as the trampolines above.
    let shared_trampoline: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(shared_executable.as_ptr()) };
    let shared_result = shared_trampoline(
        arguments[0],
        arguments[1],
        arguments[2],
        arguments[3],
        arguments[4],
        arguments[5],
    );
    let mut translated_memory = GuestMemory::new().expect("create translated guest memory");
    fill_guest_array(&mut translated_memory, array_address, &values);
    // Both trampolines hold a raw pointer to this region for the rest of the
    // run, so it lives in an `Arc` that each closure keeps alive.
    let mut translated_memory = Arc::new(translated_memory);
    let wrapped = wrap_translated_block_with_guest_memory(
        &translated,
        Arc::get_mut(&mut translated_memory).expect("the memory is not shared yet")
            as *mut GuestMemory,
    );
    let executable = create_translated_trampoline(&wrapped, 0)
        .expect("the bridge seals the translated trampoline");
    // SAFETY: the trampoline stub takes guest X0..X5 in the System V argument
    // registers and returns guest X0 in RAX; `executable` keeps the mapping
    // alive for every call below.
    let trampoline: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(executable.as_ptr()) };
    let translator_result = trampoline(
        arguments[0],
        arguments[1],
        arguments[2],
        arguments[3],
        arguments[4],
        arguments[5],
    );

    // The same block again, through a trampoline that takes the caller's guest
    // memory: the stub stores that pointer in its context, so no allocation
    // happens inside the timed path. The block itself is unchanged, which is
    // what makes the two rows a comparison of the harness rather than of the
    // translator.
    let caller_memory_executable = create_translated_trampoline_with_memory(
        &translated,
        Arc::get_mut(&mut translated_memory).expect("the memory is not shared yet"),
        0,
    )
    .expect("the bridge seals the caller-memory trampoline");
    // SAFETY: same signature as the allocating trampoline above.
    let caller_memory_trampoline: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(caller_memory_executable.as_ptr()) };
    let caller_memory_result = caller_memory_trampoline(
        arguments[0],
        arguments[1],
        arguments[2],
        arguments[3],
        arguments[4],
        arguments[5],
    );

    // Native C reference on the same nonzero ramp values.
    let native_input = values;
    let native_result = (native.array_sum)(native_input.as_ptr(), native_input.len() as u64);

    assert_ne!(
        native_result, 0,
        "the nonzero ramp must sum to a non-zero native C result"
    );
    assert_eq!(
        interpreter_result, native_result,
        "interpreter and native C reference disagree on the array-sum fixture"
    );
    assert_eq!(
        translator_result, native_result,
        "translator trampoline and native C reference disagree on the array-sum fixture"
    );
    assert_eq!(
        caller_memory_result, native_result,
        "the caller-memory trampoline and native C reference disagree on the array-sum fixture"
    );
    assert_eq!(
        shared_result, native_result,
        "the shared-epilogue block and native C reference disagree on the array-sum fixture"
    );

    let interpreter = Box::new(move || {
        plan.execute(
            black_box(arguments),
            &mut interpreter_memory,
            MAX_EXECUTION_STEPS,
        )
        .expect("interpreter executes the array-sum fixture")
    });
    let allocating_memory = Arc::clone(&translated_memory);
    let translator_allocating = Box::new(move || {
        let result = trampoline(
            black_box(arguments[0]),
            black_box(arguments[1]),
            black_box(arguments[2]),
            black_box(arguments[3]),
            black_box(arguments[4]),
            black_box(arguments[5]),
        );
        black_box(&executable);
        black_box(&allocating_memory);
        result
    });
    let caller_memory_region = Arc::clone(&translated_memory);
    let translator_caller_memory = Box::new(move || {
        let result = caller_memory_trampoline(
            black_box(arguments[0]),
            black_box(arguments[1]),
            black_box(arguments[2]),
            black_box(arguments[3]),
            black_box(arguments[4]),
            black_box(arguments[5]),
        );
        black_box(&caller_memory_executable);
        black_box(&caller_memory_region);
        result
    });
    let shared_region = Arc::clone(&shared_memory);
    let translator_caller_memory_shared_epilogue = Box::new(move || {
        let result = shared_trampoline(
            black_box(arguments[0]),
            black_box(arguments[1]),
            black_box(arguments[2]),
            black_box(arguments[3]),
            black_box(arguments[4]),
            black_box(arguments[5]),
        );
        black_box(&shared_executable);
        black_box(&shared_region);
        result
    });
    let native_function = native.array_sum;
    let native = Box::new(move || {
        (native_function)(
            black_box(native_input.as_ptr()),
            black_box(native_input.len() as u64),
        )
    });

    Paths {
        interpreter,
        translator_allocating,
        translator_caller_memory,
        translator_caller_memory_shared_epilogue,
        native,
    }
}

fn bench_backend_comparison(criterion: &mut Criterion, paths: &mut Paths) {
    let mut group = criterion.benchmark_group("backend-comparison");
    group.bench_function("interpreter-array-sum", |bencher| {
        bencher.iter(|| black_box((paths.interpreter)()));
    });
    group.bench_function("translator-array-sum-allocating", |bencher| {
        bencher.iter(|| black_box((paths.translator_allocating)()));
    });
    group.bench_function("translator-array-sum-caller-memory", |bencher| {
        bencher.iter(|| black_box((paths.translator_caller_memory)()));
    });
    group.bench_function(
        "translator-array-sum-caller-memory-shared-epilogue",
        |bencher| {
            bencher.iter(|| black_box((paths.translator_caller_memory_shared_epilogue)()));
        },
    );
    group.bench_function("native-c-array-sum", |bencher| {
        bencher.iter(|| black_box((paths.native)()));
    });
    group.finish();
}

fn main() {
    let native = compile_native_reference();
    let mut paths = build_paths(&native);
    let mut criterion = Criterion::default().configure_from_args();
    bench_backend_comparison(&mut criterion, &mut paths);
    criterion.final_summary();
}
