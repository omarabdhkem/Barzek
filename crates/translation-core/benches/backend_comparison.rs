//! Criterion benchmark comparing the three execution paths on one fixture.
//!
//! The fixture is `ARRAY_SUM` from
//! `crates/translation-core/tests/fixtures/arm64_algorithms.rs`: a loop with
//! `CBZ`/`CBNZ` conditionals and post-index `LDR` memory accesses. All three
//! paths receive the same workload, a 1024-element zero-initialized `u64`
//! guest array.
//!
//! - **Interpreter**: `InterpreterBackend::translate` produces the reference
//!   interpreter plan, executed with `ReferenceInterpreter::execute`.
//! - **Translator**: `TranslatorBackend::translate` lowers the fixture to
//!   x86_64, and the bridge's public `create_translated_trampoline` wraps it
//!   in a callable trampoline. Each trampoline call allocates a fresh zeroed
//!   `GuestMemory`, which is why the shared input is a zero-initialized array.
//! - **Native C reference**: `backend_comparison_reference.c` implements the
//!   same array-sum algorithm. It is compiled at benchmark start into a
//!   temporary directory with the system C compiler and loaded with
//!   `libloading`; it is not a build-time dependency of the library.
//!
//! Translation and compilation happen before Criterion starts timing, and
//! setup asserts that all three paths return the same result. If no C
//! compiler is available, the benchmark fails with an explicit error instead
//! of skipping the native reference.

use std::ffi::OsString;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::process::Command;

use criterion::Criterion;
use libloading::Library;
use proxy_bridge::abi_bridge::create_translated_trampoline;
use translation_core::{
    ExecutionPlan, GuestMemory, InterpreterBackend, MAX_EXECUTION_STEPS, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

#[path = "../tests/fixtures/arm64_algorithms.rs"]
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

struct Paths {
    interpreter: Box<dyn FnMut() -> u64>,
    translator: Box<dyn FnMut() -> u64>,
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
    let interpreter_result = plan
        .execute(arguments, &mut interpreter_memory, MAX_EXECUTION_STEPS)
        .expect("interpreter executes the array-sum fixture");

    // Translator path: translate once, then execute through the bridge's
    // public translated-code trampoline.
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
    let executable = create_translated_trampoline(&translated)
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

    // Native C reference on the same zero-initialized array values.
    let native_input = vec![0u64; ELEMENT_COUNT as usize];
    let native_result = (native.array_sum)(native_input.as_ptr(), native_input.len() as u64);

    assert_eq!(
        interpreter_result, native_result,
        "interpreter and native C reference disagree on the array-sum fixture"
    );
    assert_eq!(
        translator_result, native_result,
        "translator trampoline and native C reference disagree on the array-sum fixture"
    );

    let interpreter = Box::new(move || {
        plan.execute(
            black_box(arguments),
            &mut interpreter_memory,
            MAX_EXECUTION_STEPS,
        )
        .expect("interpreter executes the array-sum fixture")
    });
    let translator = Box::new(move || {
        let result = trampoline(
            black_box(arguments[0]),
            black_box(arguments[1]),
            black_box(arguments[2]),
            black_box(arguments[3]),
            black_box(arguments[4]),
            black_box(arguments[5]),
        );
        black_box(&executable);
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
        translator,
        native,
    }
}

fn bench_backend_comparison(criterion: &mut Criterion, paths: &mut Paths) {
    let mut group = criterion.benchmark_group("backend-comparison");
    group.bench_function("interpreter-array-sum", |bencher| {
        bencher.iter(|| black_box((paths.interpreter)()));
    });
    group.bench_function("translator-array-sum", |bencher| {
        bencher.iter(|| black_box((paths.translator)()));
    });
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
