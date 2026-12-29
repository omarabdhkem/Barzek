//! Step 2 of the repair plan: the guest enters with its own stack.
//!
//! Two assertions, and they fail for different reasons. The first is the
//! architectural one - a function that saves its argument on the stack and reads
//! it back returns it, which it cannot do if `sp` is not a stack pointer. The
//! second names the value: `sp` at entry is the pointer of the memory region the
//! run was given, which is the same field the interpreter reads. A translated
//! path that invents its own answer here diverges from the interpreter without
//! any instruction being wrong, which is what this pair is for.

use translation_core::guest::code_map::code_map_for;
use translation_core::guest::elf::LoadedLibrary;
use translation_core::guest::images::image;
use translation_core::{
    GuestContext, GuestMemory, InterpreterBackend, MAX_EXECUTION_STEPS, TranslationBackend,
    TranslationRequest, TranslationRuntime,
};

fn loaded() -> (tempfile::TempDir, LoadedLibrary) {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("libbarzek_images.so");
    std::fs::write(&path, image()).expect("write the fixture");
    let library = LoadedLibrary::load(&path).expect("the loader reads the fixture");
    (directory, library)
}

fn interpreted(library: &LoadedLibrary, name: &str, arguments: [u64; 6]) -> u64 {
    let symbol = library.symbol(name).expect("the fixture symbol");
    let address = symbol.address;
    let code = library
        .code_for(&symbol)
        .expect("the fixture code")
        .to_vec();
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code: &code,
            guest_address: address,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(library.base(), library.image().to_vec())
        .expect("map the image");
    plan.execute_with_state(arguments, &mut memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body")
        .registers[0]
}

fn translated(library: &LoadedLibrary, name: &str, arguments: [u64; 6]) -> (u64, u64) {
    let address = library.symbol(name).expect("the fixture symbol").address;
    let map = code_map_for(library).expect("the map builds");
    let runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(library.base(), library.image().to_vec())
        .expect("map the image");
    let entry_sp = memory.stack_pointer();
    let mut registers = [0u64; 31];
    registers[..6].copy_from_slice(&arguments);
    let mut context = GuestContext::dispatched();
    context.registers = registers;
    context.sp = entry_sp;
    context.flags = 0;
    context.fault = 0;
    context.memory = &mut memory;
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    let result = runtime
        .call(address, &mut context)
        .expect("the chain returns a result");
    assert_eq!(
        context.fault, 0,
        "the translated run faulted with code {}",
        context.fault
    );
    (result, entry_sp)
}

#[test]
fn a_function_that_saves_its_argument_on_the_stack_returns_it() {
    let (_directory, library) = loaded();
    let (translated, _) = translated(&library, "stack_round_trip", [5, 0, 0, 0, 0, 0]);
    let interpreted = interpreted(&library, "stack_round_trip", [5, 0, 0, 0, 0, 0]);
    assert_eq!(interpreted, 5, "the interpreter reads its own frame back");
    assert_eq!(
        translated, 5,
        "and the translator reads the same frame back"
    );
}

#[test]
fn the_stack_pointer_at_entry_is_the_memory_regions_own() {
    let (_directory, library) = loaded();
    let (translated, entry_sp) = translated(&library, "sp_probe", [0; 6]);
    let interpreted = interpreted(&library, "sp_probe", [0; 6]);
    assert_ne!(
        entry_sp, 0,
        "a stack pointer of zero is not a stack pointer"
    );
    assert_eq!(
        interpreted, entry_sp,
        "the interpreter enters at the region's stack pointer"
    );
    assert_eq!(
        translated, entry_sp,
        "and so does the translator: one number, two backends"
    );
}
