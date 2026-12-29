//! A unit translated in one runtime can be seeded into another, untranslated.
//!
//! This is the runtime half of a disk cache keyed on the entry: the bytes come
//! from elsewhere, the runtime uses them, and its translation counter must not
//! move - a seeded block was not translated here. The entry address is part of
//! what the bytes mean, because the deltas inside them were measured from it.

use translation_core::guest::code_map::code_map_for;
use translation_core::guest::elf::LoadedLibrary;
use translation_core::guest::images;
use translation_core::{GuestContext, GuestMemory, MAX_EXECUTION_STEPS, TranslationRuntime};

fn library(directory: &std::path::Path) -> LoadedLibrary {
    let path = directory.join("libbarzek_images.so");
    std::fs::write(&path, images::image()).expect("write the fixture");
    LoadedLibrary::load(&path).expect("load the fixture")
}

fn context(entry: u64, memory: &mut GuestMemory, arguments: [u64; 2]) -> GuestContext {
    let mut context = GuestContext::entered_at(entry);
    context.registers[0] = arguments[0];
    context.registers[1] = arguments[1];
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    context
}

#[test]
fn a_seeded_unit_answers_without_translating() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let library = library(directory.path());
    let symbol = library.symbol("calls_add").expect("calls_add is defined");
    let map = code_map_for(&library).expect("a code map");

    // The first runtime translates the unit and hands its bytes out.
    let first = TranslationRuntime::new(map.clone());
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut first_context = context(symbol.address, &mut memory, [20, 22]);
    assert_eq!(
        first
            .call(symbol.address, &mut first_context)
            .expect("the call"),
        42
    );
    let bytes = first
        .translated_bytes(symbol.address)
        .expect("the unit the runtime translated");
    assert_eq!(first.translations(), 1, "one unit, translated once");

    // The second runtime is seeded with them and translates nothing.
    let second = TranslationRuntime::new(map);
    second.seed(symbol.address, &bytes).expect("seed the unit");
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut second_context = context(symbol.address, &mut memory, [1, 2]);
    assert_eq!(
        second
            .call(symbol.address, &mut second_context)
            .expect("the call"),
        3
    );
    assert_eq!(
        second.translations(),
        0,
        "a seeded unit is used, not translated again"
    );
    assert_eq!(second.cached_addresses(), vec![symbol.address]);
}
