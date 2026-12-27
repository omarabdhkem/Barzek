//! The census's map builder and the loader's map builder, compared by running both.
//!
//! `the_two_builders_of_a_map_agree_on_which_addresses_are_bodies` in `elf.rs`
//! compares `code_map_for` with `code_map_from_bodies`, and `code_map_for` calls
//! `code_map_from_bodies`: the behavioural half of that test compares the function
//! with itself. What it cannot see is the census, whose builder is
//! `examples/real_coverage.rs` and whose map is what `docs/COVERAGE.md` reports.
//!
//! The census now builds through `code_map_from_function_rows`, so this compares
//! the two paths that actually produce a map for an image: the loader's, from a
//! `LoadedLibrary`, and the census's, from rows and the image bytes. Both are run
//! here on one object and the maps are compared, so a change that makes the census
//! split differently fails a test instead of moving a published number.

use proxy_bridge::code_map::{code_map_for, code_map_from_function_rows};
use proxy_bridge::elf::LoadedLibrary;

/// Both builders on the same object: the same body starts, and the same slots.
#[test]
fn the_census_builder_and_the_loader_builder_agree_on_one_object() {
    let image = proxy_bridge::fixtures::image_with_a_call();
    let library = LoadedLibrary::from_bytes(&image).expect("the synthetic object loads");
    let loader = code_map_for(&library).expect("the loader's map builds");
    let base = library.base();
    let rows: Vec<(u64, u64, u64)> = library
        .symbols()
        .expect("the object's symbols read")
        .iter()
        .map(|symbol| (symbol.address, symbol.address - base, symbol.size))
        .collect();
    let census = code_map_from_function_rows(&rows, &image, library.got_slots())
        .expect("the census's map builds");

    assert_eq!(
        census.addresses().collect::<Vec<_>>(),
        loader.addresses().collect::<Vec<_>>(),
        "the two builders name different bodies for the same object"
    );
    for (slot, _) in library.got_slots() {
        assert_eq!(
            census.slot_value(*slot),
            loader.slot_value(*slot),
            "the two builders disagree on the slot at {slot:#x}"
        );
    }
}

/// The guard's own floor: the object it runs on has to have a body that is not a
/// function entry, or a builder that stopped splitting would agree with one that
/// never split and the test above would pass on nothing.
#[test]
fn the_object_the_guard_uses_has_a_body_the_split_creates() {
    let image = proxy_bridge::fixtures::image_with_a_call();
    let library = LoadedLibrary::from_bytes(&image).expect("the synthetic object loads");
    let loader = code_map_for(&library).expect("the loader's map builds");
    let functions = library.symbols().expect("the object's symbols read").len();
    assert!(
        loader.addresses().count() > functions,
        "the map has {} bodies for {} functions: nothing here is a split",
        loader.addresses().count(),
        functions
    );
}
