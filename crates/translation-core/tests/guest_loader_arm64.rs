//! Step 1 of the repair plan: the loader is engine work, and a function it loads
//! runs on both backends and answers the same.
//!
//! This file is the loader's first test from inside `translation-core`. Before
//! it, the loader lived in the Android bridge, so the engine could not load an
//! object at all and the only way to run a real function was through the bridge -
//! which is the split the plan exists to remove. The assertion is a number the
//! fixture's own instruction produces: `add x0, x0, x1` over the two arguments.

use translation_core::guest::code_map::code_map_for;
use translation_core::guest::elf::LoadedLibrary;
use translation_core::guest::images::image;
use translation_core::{
    GuestContext, GuestMemory, InterpreterBackend, MAX_EXECUTION_STEPS, TranslationBackend,
    TranslationRequest, TranslationRuntime,
};

/// The two backends' answer to one call, which must agree.
fn run_on_both_backends(library: &LoadedLibrary, name: &str, arguments: [u64; 6]) -> (u64, u64) {
    let symbol = library.symbol(name).expect("the fixture symbol");
    // The address the map is keyed by is the one the loader assigned, which is
    // `base + st_value`; the fixture's own offset is not the guest address.
    let address = symbol.address;
    let code = library
        .code_for(&symbol)
        .expect("the fixture code")
        .to_vec();

    let interpreter = InterpreterBackend::new();
    let block = interpreter
        .translate(&TranslationRequest {
            code: &code,
            guest_address: address,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut interpreted_memory = GuestMemory::new().expect("guest memory");
    interpreted_memory
        .map_region(library.base(), library.image().to_vec())
        .expect("map the image");
    let interpreted = plan
        .execute_with_state(arguments, &mut interpreted_memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body")
        .registers[0];

    let map = code_map_for(library).expect("the map builds");
    let runtime = TranslationRuntime::new(map);
    let mut translated_memory = GuestMemory::new().expect("guest memory");
    translated_memory
        .map_region(library.base(), library.image().to_vec())
        .expect("map the image");
    let mut registers = [0u64; 31];
    registers[..6].copy_from_slice(&arguments);
    let mut context = GuestContext::dispatched();
    context.registers = registers;
    context.sp = translated_memory.stack_pointer();
    context.flags = 0;
    context.fault = 0;
    context.memory = &mut translated_memory;
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    let translated = runtime.call(address, &mut context);
    assert_eq!(
        context.fault, 0,
        "the translated run faulted with code {}",
        context.fault
    );

    assert_eq!(
        translated, interpreted,
        "the two backends disagree about the same function"
    );
    (translated, interpreted)
}

#[test]
fn a_function_loaded_by_the_engine_runs_on_both_backends() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("libbarzek_images.so");
    std::fs::write(&path, image()).expect("write the fixture");
    let library = LoadedLibrary::load(&path).expect("the loader reads the fixture");

    let (translated, interpreted) = run_on_both_backends(&library, "add", [20, 22, 0, 0, 0, 0]);
    assert_eq!(translated, 42, "add 20 22, on the translator");
    assert_eq!(interpreted, 42, "add 20 22, on the interpreter");
}
