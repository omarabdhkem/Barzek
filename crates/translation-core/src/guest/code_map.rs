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
//!
//! A function is not one region: a chain re-enters a caller at the instruction
//! after its call, and the dispatcher only enters an address the map names as a
//! body, so a body is split at its call sites. That is what
//! [`split_at_call_sites`] does, and every builder of a map goes through it.

use crate::{CodeMap, CodeMapError};

use crate::arm64::{Arm64Instruction, decode};
use crate::guest::elf::{ElfError, LoadedLibrary};

/// Build a code map covering every function `library` defines.
///
/// Two names for one address - an alias - describe one body, so the second is
/// skipped rather than refused: the map's job is to say what code lives at an
/// address, and two names do not make two answers.
pub fn code_map_for(library: &LoadedLibrary) -> Result<CodeMap, ElfError> {
    let mut bodies: Vec<(u64, Vec<u8>)> = Vec::new();
    for symbol in library.symbols()? {
        bodies.push((symbol.address, library.code_for(&symbol)?.to_vec()));
    }
    // Bodies no symbol names. A stripped object keeps its unwind tables, and an
    // FDE names a start for every function the unwinder can cross, so the map
    // takes each of those starts whose body decodes to a terminator.
    //
    // It does not ask whether the translator accepts the body: the map says
    // where bodies are, the translator says what can be done with them. A map
    // that held only what lowers would answer a call to an undecodable-but-real
    // body with "no body here", when the truth is that the body exists and the
    // decoder refuses it - and the translator's own refusal names the word.
    let image = library.image();
    let base = library.base();
    let known: std::collections::BTreeSet<u64> =
        bodies.iter().map(|(address, _)| *address).collect();
    for (start, end) in library.fde_ranges() {
        let (start, end) = (base + start, base + end);
        if known.contains(&start) {
            continue;
        }
        let (Ok(from), Ok(to)) = (usize::try_from(start - base), usize::try_from(end - base))
        else {
            continue;
        };
        let Some(code) = image.get(from..to) else {
            continue;
        };
        if decodes_to_a_terminator(code) {
            bodies.push((start, code.to_vec()));
        }
    }
    // What the loader wrote into a GOT slot is the only thing that tells the
    // translator where an indirect call goes, so it travels with the map.
    let slots: Vec<(u64, u64)> = library.got_slots().to_vec();
    code_map_from_bodies(&bodies, &slots).map_err(|error| ElfError::Malformed(error.to_string()))
}

/// A map built from an image's function rows.
///
/// The census reads an image itself rather than through [`LoadedLibrary`], so its
/// bodies come from `(address, file offset, size)` rows and the image bytes. It
/// goes through this function instead of assembling a map of its own, which is
/// what makes the census and the loader one builder with two callers rather than
/// two builders that happen to agree today.
///
/// A row whose bytes are not in the image, or whose size is zero, names no body
/// and is skipped: a symbol without code is an address the map does not cover
/// rather than a body of no bytes.
#[doc(hidden)]
pub fn code_map_from_function_rows(
    rows: &[(u64, u64, u64)],
    bytes: &[u8],
    slots: &[(u64, u64)],
) -> Result<CodeMap, CodeMapError> {
    let mut bodies: Vec<(u64, Vec<u8>)> = Vec::with_capacity(rows.len());
    for (address, offset, size) in rows {
        let Ok(offset) = usize::try_from(*offset) else {
            continue;
        };
        let Some(end) = offset.checked_add(usize::try_from(*size).unwrap_or(usize::MAX)) else {
            continue;
        };
        let Some(code) = bytes.get(offset..end) else {
            continue;
        };
        if code.is_empty() {
            continue;
        }
        bodies.push((*address, code.to_vec()));
    }
    code_map_from_bodies(&bodies, slots)
}

/// A map built from function bodies and the slots the loader wrote.
///
/// Every caller that builds a map from an image goes through this: the runtime
/// loader through [`code_map_for`], and the census through the same function, so
/// the two cannot map the same image differently.
///
/// Each body is split at its call sites by [`split_at_call_sites`], because a
/// return address is an address execution enters and the map has to name it. Two
/// names for one address are one body, so an overlap is skipped rather than
/// refused: a symbol's range can include bytes another symbol already named.
pub fn code_map_from_bodies(
    bodies: &[(u64, Vec<u8>)],
    slots: &[(u64, u64)],
) -> Result<CodeMap, CodeMapError> {
    let mut map = CodeMap::new();
    for (address, code) in bodies {
        for (region, bytes) in split_at_call_sites(*address, code) {
            match map.insert(region, bytes.to_vec()) {
                Ok(()) | Err(CodeMapError::OverlappingRegion { .. }) => {}
                Err(error) => return Err(error),
            }
        }
    }
    for (slot, value) in slots {
        map.insert_slot(*slot, *value);
    }
    Ok(map)
}

/// The regions a body at `address` is entered at: its start, and the instruction
/// after every call in it.
///
/// `BL` writes the address of the next instruction to `X30` and `BLR` writes the
/// same, so both are a place execution comes back to. A call that is the last
/// word of the body has no instruction after it and splits nothing.
///
/// The scan is over the encodings, not over a decode: a word that happens to look
/// like a call inside a literal pool splits the body there, which costs one
/// translation of a range that is never entered and never changes what runs.
pub fn split_at_call_sites(address: u64, code: &[u8]) -> Vec<(u64, &[u8])> {
    let mut starts: Vec<usize> = vec![0];
    for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
        let word = u32::from_le_bytes(*chunk);
        let is_call = word & 0xfc00_0000 == 0x9400_0000 // BL
            || word & 0xffff_fc1f == 0xd63f_0000; // BLR
        let next = index + 1;
        if is_call && next * 4 < code.len() {
            starts.push(next * 4);
        }
    }
    let mut regions = Vec::with_capacity(starts.len());
    for (position, start) in starts.iter().enumerate() {
        let end = starts.get(position + 1).copied().unwrap_or(code.len());
        regions.push((address + *start as u64, &code[*start..end]));
    }
    regions
}

/// Does this body decode, instruction by instruction, to a `ret` or a branch
/// that leaves it?
///
/// The map needs a length it can trust before it will hold a body, and a body
/// that runs into a word the decoder refuses, or off its end without a
/// terminator, has no such length. Whether the translator can then lower it is a
/// separate question, asked later and answered by the translator itself.
fn decodes_to_a_terminator(code: &[u8]) -> bool {
    if code.is_empty() || !code.len().is_multiple_of(4) {
        return false;
    }
    let end = code.len() as u64;
    for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
        let Ok(instruction) = decode(u32::from_le_bytes(*chunk), index * 4) else {
            return false;
        };
        match instruction {
            Arm64Instruction::Return => return true,
            Arm64Instruction::Branch { displacement } => {
                let here = (index as u64) * 4;
                let target = here.wrapping_add(displacement as u64);
                if target >= end {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}
