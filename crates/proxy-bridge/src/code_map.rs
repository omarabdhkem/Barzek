//! A translation code map built from a loaded library.
//!
//! The translator takes a code map instead of a single body so that a direct
//! call can name an address outside the body being translated and find the code
//! there. This module is where that map comes from: one region per function the
//! image defines, at the address the loader gave it, holding the bytes the ELF
//! records for it.
//!
//! A symbol with no size has no body to translate, and a symbol another image
//! provides has no code here; both are left out, so a call to one of them is an
//! address the map does not cover rather than a body of zero bytes.

use translation_core::{CodeMap, CodeMapError};

use crate::elf::{ElfError, LoadedLibrary};

/// Build a code map covering every function `library` defines.
///
/// Two names for one address - an alias - describe one body, so the second is
/// skipped rather than refused: the map's job is to say what code lives at an
/// address, and two names do not make two answers.
pub fn code_map_for(library: &LoadedLibrary) -> Result<CodeMap, ElfError> {
    let mut map = CodeMap::new();
    for symbol in library.symbols()? {
        let code = library.code_for(&symbol)?.to_vec();
        match map.insert(symbol.address, code) {
            Ok(()) | Err(CodeMapError::OverlappingRegion { .. }) => {}
            Err(error) => return Err(ElfError::Malformed(error.to_string())),
        }
    }
    // What the loader wrote into a GOT slot is the only thing that tells the
    // translator where an indirect call goes, so it travels with the map.
    for (slot, value) in library.got_slots() {
        map.insert_slot(*slot, *value);
    }
    Ok(map)
}
