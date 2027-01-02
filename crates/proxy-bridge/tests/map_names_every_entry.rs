//! The map's body set against the set of addresses execution can enter.
//!
//! A measurement written as a test. The set is enumerated from the image rather
//! than sampled: a property that only asks about the members that already hold
//! is a guard that counts instead of checking.
//!
//! Execution can enter at:
//!
//! 1. a symbol's start;
//! 2. the instruction after a `BL` or `BLR`, which is where the callee returns;
//! 3. a direct `B` or `BL` target from inside a body, which is another body;
//! 4. an address an `ifunc` slot returns, which the loader records.
//!
//! Kinds 1 and 2 are what `split_at_call_sites` builds. Kind 3 is what the unit
//! closure was synthesising by carrying the callee. Kind 4 needs an image with an
//! `ifunc`; this fixture has none, so it contributes zero here and is named
//! rather than left out.
//!
//! The fixture matters: it exports one symbol whose size covers a local callee,
//! so the call target inside it is an address no symbol names. An image where
//! every call target is a symbol would pass this test without the map having to
//! name anything it does not already name.

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use translation_core::guest::code_map::code_map_for;
use translation_core::guest::elf::LoadedLibrary;

/// The v0.5 definition-of-done body: a loop that calls `nested_increment`, which
/// is inside this symbol's range and is not a symbol of its own.
const LOOP_AND_CALL: &[u32] = &[
    0xaa1e_03e7,
    0xd280_0006,
    0xd280_0024,
    0xf900_0022,
    0xf940_0025,
    0xeb00_00df,
    0x5400_0100,
    0xf100_28bf,
    0x5400_0063,
    0xcb04_00a5,
    0x1400_0002,
    0x8b04_00a5,
    0x8b04_00c6,
    0x17ff_fff8,
    0xf900_0025,
    0xaa05_03e0,
    0x9400_0003,
    0xaa07_03fe,
    0xd65f_03c0,
    0x8b04_0000,
    0xd65f_03c0,
];

fn loaded(directory: &Path) -> LoadedLibrary {
    let path = directory.join("libmap_names_every_entry.so");
    std::fs::write(
        &path,
        common::synthetic_library(&[("definition_of_done", LOOP_AND_CALL)]),
    )
    .expect("write the fixture");
    LoadedLibrary::load(&path).expect("load the fixture")
}

#[test]
fn the_map_names_every_address_execution_can_enter() {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let library = loaded(directory.path());
    let map = code_map_for(&library).expect("a code map for the image");

    let mut kinds: BTreeMap<&'static str, (usize, usize)> = BTreeMap::new();

    for symbol in library.symbols().expect("symbols") {
        let named = map.body_at(symbol.address).is_some();
        let entry = kinds.entry("symbol start").or_insert((0, 0));
        entry.0 += 1;
        if named {
            entry.1 += 1;
        }
        let Ok(code) = library.code_for(&symbol) else {
            continue;
        };
        for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
            let word = u32::from_le_bytes(*chunk);
            let here = symbol.address + (index as u64) * 4;
            let is_bl = word & 0xfc00_0000 == 0x9400_0000;
            let is_b = word & 0xfc00_0000 == 0x1400_0000;
            if is_bl {
                let next = here + 4;
                let named = map.body_at(next).is_some();
                let entry = kinds.entry("return address").or_insert((0, 0));
                entry.0 += 1;
                if named {
                    entry.1 += 1;
                }
            }
            if is_bl || is_b {
                let imm = (word & 0x03ff_ffff) as i32;
                let imm = if imm & 0x0200_0000 != 0 {
                    imm | !0x03ff_ffffi32
                } else {
                    imm
                };
                let target = here.wrapping_add((imm as i64 * 4) as u64);
                // Only a target that leaves its own body is an entry the map has
                // to name. A backward branch inside the same body is not: the
                // unit reaches it by a label, and no chain ever enters there.
                let leaves = match map.region_of(here) {
                    Some((start, _)) => match map.body_at(start) {
                        Some(body) => !(start..start + body.len() as u64).contains(&target),
                        None => true,
                    },
                    None => true,
                };
                if target != here && leaves && map.contains(target) {
                    let named = map.body_at(target).is_some();
                    let entry = kinds.entry("call or branch target").or_insert((0, 0));
                    entry.0 += 1;
                    if named {
                        entry.1 += 1;
                    }
                }
            }
        }
    }

    let mut total = 0usize;
    let mut named = 0usize;
    println!("enterable addresses by kind (named of total):");
    for (kind, (all, bodies)) in &kinds {
        println!("  {kind:<24} {bodies:>4} of {all:>4}");
        total += all;
        named += bodies;
    }
    println!("  {:<24} {named:>4} of {total:>4}", "TOTAL");

    assert_eq!(
        named,
        total,
        "every address execution can enter must be a body in the map; {} of {total} are not",
        total - named
    );
}
