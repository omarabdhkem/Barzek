//! The census example builds its map with the engine's shared builder.
//!
//! This is the cheap half of the guard, and it lives here because the example is
//! the bridge's: `tests/census_map.rs` runs both builders on one object and
//! compares the maps, which catches a divergence in behaviour, while this reads
//! the example's own source and catches the census quietly going back to
//! inserting one region per function of its own. The engine cannot carry it - a
//! core test reading a consumer's source is the dependency the seam forbids.

#[test]
fn the_census_builds_its_map_with_the_shared_builder() {
    const EXAMPLE: &str = include_str!("../examples/real_coverage.rs");
    assert!(
        EXAMPLE.contains("code_map_from_function_rows"),
        "the census has to build its map with the shared builder"
    );
    assert!(
        !EXAMPLE.contains("map.insert(function.address"),
        "the census must not insert one region per function of its own"
    );
}
