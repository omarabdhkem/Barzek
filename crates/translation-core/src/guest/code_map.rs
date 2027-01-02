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

use crate::arm64::decode;
use crate::guest::elf::{ElfError, LibrarySet, LoadedLibrary};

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
    // takes each of those starts that begins with an instruction.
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
        // An FDE range ends where the unwinder was told it ends, which is the
        // next function's alignment boundary rather than this function's last
        // instruction. On a musl image, where a symbol with `st_size == 0`
        // produces no body at all, that padding is the only extent the function
        // has: `__set_thread_area` is twelve bytes and its range is sixteen, so
        // the body ended in two `0x00000000` words that are not instructions and
        // the whole function was refused.
        //
        // The trim is trailing zero words only, and it is deliberately not a
        // truncation at the first terminator: `envz_merge` ends with `ret` at
        // `0x9bd74` and has a real `mov w0, #0; ret` fragment at `0x9bd78`, and
        // cutting at the terminator would delete it.
        let code = trim_trailing_zero_words(code);
        if fde_range_is_a_body(code) {
            bodies.push((start, code.to_vec()));
        }
    }
    // What the loader wrote into a GOT slot is the only thing that tells the
    // translator where an indirect call goes, so it travels with the map.
    let slots: Vec<(u64, u64)> = library.got_slots().to_vec();
    code_map_from_bodies(&bodies, &slots).map_err(|error| ElfError::Malformed(error.to_string()))
}

/// Build one code map covering every object in a loaded set.
///
/// A library runs with its imports bound: a function in it calls `memcpy` and the
/// call lands in another object's body. A map holding only the root object
/// refuses every such call with "no region of the code map covers", which is a
/// statement about the map rather than about the engine.
///
/// The bodies come from [`code_map_for`] one object at a time and are assembled
/// by [`code_map_from_bodies`], so there is still one builder that decides what a
/// body is. Two objects sit at different window bases and their bodies abut at
/// boundaries rather than overlapping, which is why a plain insert is enough here.
pub fn code_map_for_set(set: &LibrarySet) -> Result<CodeMap, ElfError> {
    let mut bodies: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut slots: Vec<(u64, u64)> = Vec::new();
    for object in set.objects() {
        let one = code_map_for(object)?;
        for address in one.addresses() {
            if let Some(body) = one.body_at(address) {
                bodies.push((address, body.to_vec()));
            }
        }
        slots.extend_from_slice(object.got_slots());
    }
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

/// The regions a body at `address` is entered at: its start, the instruction
/// after every call in it, and the target of every direct call inside it.
///
/// `BL` writes the address of the next instruction to `X30` and `BLR` writes the
/// same, so both are a place execution comes back to. A call that is the last
/// word of the body has no instruction after it and splits nothing.
///
/// A direct call's **target** is a place execution enters too, and it is not
/// always the start of another symbol's body: a compiler that places a cold
/// fragment after the function's own `ret`, inside the range the symbol's size
/// covers, leaves a `bl` whose target is in the middle of the body it is in.
/// `envz_merge` in libc 2.41 for arm64 is exactly that - its body runs
/// `0x9bca4` to `0x9bd80`, ends its warm path with `ret` at `0x9bd74`, and calls
/// `0x9bd78`, a `mov w0, #0; ret` fragment the map did not name. The call was
/// refused as an address inside a region where no body starts, and the function
/// died on its own call. So a direct call target inside the body cuts it too.
///
/// An unconditional `b` target inside the body does **not** cut it: a branch
/// stays inside the translated block, which resolves it against its own labels,
/// and cutting at a loop head would turn every iteration into a dispatch.
///
/// The scan is over the encodings, not over a decode: a word that happens to look
/// like a call inside a literal pool splits the body there, which costs one
/// translation of a range that is never entered and never changes what runs. The
/// same is true of a target such a word names: the cut lands at a word boundary
/// inside the body and the pieces on either side are still translated as bodies.
pub fn split_at_call_sites(address: u64, code: &[u8]) -> Vec<(u64, &[u8])> {
    let len = code.len();
    let words: Vec<u32> = code
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    let mut starts: Vec<usize> = vec![0];
    // Every immediate branch inside this body, as (where it is, where it goes).
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for (index, &word) in words.iter().enumerate() {
        let offset = index * 4;
        let is_bl = word & 0xfc00_0000 == 0x9400_0000;
        let is_blr = word & 0xffff_fc1f == 0xd63f_0000;
        if (is_bl || is_blr) && offset + 4 < len {
            starts.push(offset + 4);
        }
        let Some(target) = immediate_target(index, word) else {
            continue;
        };
        if target <= 0 || target >= len as i64 {
            continue;
        }
        let target = target as usize;
        if is_bl {
            // A call always leaves the block and comes back through the map, so
            // its target is a body start whether or not it is inside this one.
            starts.push(target);
        } else {
            edges.push((offset, target));
        }
    }
    // A branch whose target a call-site cut has separated from it cannot be a
    // local edge any more: the piece the branch is in does not hold the words it
    // jumps to, so the branch is resolved through the map and the target has to
    // be a body start. A branch whose target is in the same piece stays a local
    // jump, which is what keeps a loop head from becoming a dispatch.
    loop {
        starts.sort_unstable();
        starts.dedup();
        let mut added = false;
        for &(from, to) in &edges {
            if starts.binary_search(&to).is_ok() {
                continue;
            }
            if piece_of(&starts, from, len) != piece_of(&starts, to, len) {
                starts.push(to);
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    let mut regions = Vec::with_capacity(starts.len());
    for (position, start) in starts.iter().enumerate() {
        let end = starts.get(position + 1).copied().unwrap_or(len);
        regions.push((address + *start as u64, &code[*start..end]));
    }
    regions
}

/// The start of the piece `offset` falls in, given the sorted starts of a body.
fn piece_of(starts: &[usize], offset: usize, len: usize) -> Option<usize> {
    if offset >= len {
        return None;
    }
    starts.iter().rev().find(|start| **start <= offset).copied()
}

/// Where an immediate branch at `index` goes, as a byte offset inside its body,
/// or `None` when the word is not one of the branch encodings that carries a
/// displacement.
///
/// Read from the encoding fields rather than from a decode: this is the map
/// deciding where a body starts, and the decoder is the thing it must not take
/// its answer from.
fn immediate_target(index: usize, word: u32) -> Option<i64> {
    let here = (index as i64) * 4;
    // `B` and `BL`: imm26, shifted by two.
    if word >> 26 == 0b00_0101 || word >> 26 == 0b10_0101 {
        return Some(here + sign_extend(word & 0x03ff_ffff, 26) * 4);
    }
    // `B.cond`, `CBZ`/`CBNZ`: imm19, shifted by two.
    if (word >> 24) & 0xfe == 0x54 || (word >> 24) & 0xfe == 0xb4 {
        return Some(here + sign_extend((word >> 5) & 0x7ffff, 19) * 4);
    }
    // `TBZ`/`TBNZ`: imm14, shifted by two.
    if (word >> 24) & 0xfe == 0x36 {
        return Some(here + sign_extend((word >> 5) & 0x3fff, 14) * 4);
    }
    None
}

/// The value of a `bits`-wide field, sign extended.
fn sign_extend(value: u32, bits: u32) -> i64 {
    let shift = 32 - bits;
    ((value << shift) as i32 >> shift) as i64
}

/// Drop the zero words a body carries past its last instruction.
///
/// `0x00000000` is `UDF #0`, the permanently-undefined encoding: it traps if it
/// runs, and a compiler never emits it as code. At the end of an FDE range it is
/// the linker's alignment padding, and a body that keeps it cannot be translated.
fn trim_trailing_zero_words(code: &[u8]) -> &[u8] {
    let mut end = code.len();
    while end >= 4 && code[end - 4..end] == [0, 0, 0, 0] {
        end -= 4;
    }
    &code[..end]
}

/// Whether an FDE range is a body the map should hold.
///
/// The FDE is the authority on where a function starts and how long it is: the
/// compiler wrote it for the unwinder, and it covers the function whether or not
/// the body ends in a word this crate's decoder recognises. So the map asks one
/// question of a range - does it begin with an instruction - and leaves the rest
/// to the translator, which refuses a word it cannot lower by naming it. That is
/// the same principle the symbol path already follows: the map says where bodies
/// are, the translator says what can be done with them.
///
/// Measured on Debian's `busybox-static` 1:1.35.0 for arm64, the acceptance
/// binary of `maabar-pin-2` (1,846,504 bytes, sha256 `61781806...`): of 1,796
/// FDE ranges, the terminator gate this replaces dropped **88**. Forty-three
/// failed on a word the decoder refuses, and only **3** of those at the very
/// first word; 45 decoded everywhere and ended without a terminator, 27 of them
/// in a call. One of the 88 was `0x404964` - the body the emulator stopped at:
/// 856 bytes, refused because of `mrs x0, midr_el1` at `+0x1f0`, a decoder gap
/// that became a function the map did not have. With this rule the same image
/// drops 3.
#[doc(hidden)]
pub fn fde_range_is_a_body(code: &[u8]) -> bool {
    if code.is_empty() || !code.len().is_multiple_of(4) {
        return false;
    }
    let first: [u8; 4] = code[..4].try_into().expect("four bytes");
    decode(u32::from_le_bytes(first), 0).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TranslationRuntime;

    const RET: u32 = 0xd65f_03c0;
    const NOP: u32 = 0xd503_201f;
    /// `mov w0, #0`.
    const MOV_W0_ZERO: u32 = 0x5280_0000;

    /// A `bl` from `from` to `to`, encoded from the fields rather than from the
    /// decoder: the test's oracle is the encoding, not the code under test.
    fn bl(from: u64, to: u64) -> u32 {
        let displacement = (to as i64 - from as i64) >> 2;
        assert!(
            (0..(1 << 25)).contains(&displacement),
            "a bl in this test reaches forward inside its own body"
        );
        0x9400_0000 | displacement as u32
    }

    fn words(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    /// The shape `envz_merge` in libc 2.41 for arm64 has, at the size the file
    /// gives it: a body whose own `bl` names an address inside it.
    ///
    /// In the real one the body starts at `0x9bca4`, ends at `0x9bd80`, and the
    /// call at the end of the warm path names `0x9bd78` - a `mov w0, #0; ret`
    /// fragment placed after the function's own `ret`, inside the range the
    /// symbol's size covers. The map holds the whole range as one body, so the
    /// call target is an address inside a region where no body starts, and the
    /// call is refused: `envz_merge` translates and then dies on its own call.
    #[test]
    fn a_call_to_an_address_inside_its_own_body_names_a_body_there() {
        let start = 0x1000;
        let fragment = 0x1010;
        let body = words(&[bl(0x1000, fragment), RET, NOP, NOP, MOV_W0_ZERO, RET]);
        let map = code_map_from_bodies(&[(start, body)], &[]).expect("a map over one body");

        assert_eq!(
            map.body_at(fragment),
            Some(&words(&[MOV_W0_ZERO, RET])[..]),
            "the address the body's own call names is a body start, holding the words there"
        );
        assert_eq!(
            map.body_at(start + 0x14),
            None,
            "an address after the last terminator is not a body, so the assertion above is about \
             the call target and not about the map naming every address"
        );

        let runtime = TranslationRuntime::new(map);
        runtime
            .translates(start)
            .expect("a body whose call target is inside itself translates");
    }

    /// `cbz x3, label` with `label` `displacement` bytes away.
    fn cbz_x3(from: u64, to: u64) -> u32 {
        let displacement = (to as i64 - from as i64) >> 2;
        assert!(
            (0..(1 << 18)).contains(&displacement),
            "a cbz in this test reaches forward inside its own body"
        );
        0xb400_0000 | ((displacement as u32) << 5) | 3
    }

    /// The other half of `envz_merge`'s shape, and the one that made the first
    /// half insufficient: the fragment is entered by a **conditional branch**
    /// (`0x9bca8: cbz x3, 0x9bd78`), and a call-site cut sits between the branch
    /// and its target.
    ///
    /// A body is cut at its call sites, so the piece the branch is in ends at the
    /// call and does not hold the words the branch jumps to. The branch stops
    /// being a local edge and is resolved through the map - and the map did not
    /// name the target, so the function was refused at its own `cbz`.
    #[test]
    fn a_branch_across_a_call_site_cut_names_a_body_at_its_target() {
        let start = 0x1000;
        let fragment = 0x1020;
        let callee = 0x2000;
        let body = words(&[
            cbz_x3(0x1000, fragment),
            RET,
            NOP,
            bl(0x100c, callee),
            RET,
            NOP,
            NOP,
            NOP,
            MOV_W0_ZERO,
            RET,
        ]);
        let map = code_map_from_bodies(&[(start, body), (callee, words(&[RET]))], &[])
            .expect("a map over the body and its callee");

        assert_eq!(
            map.body_at(start + 0x10),
            Some(&words(&[RET, NOP, NOP, NOP])[..]),
            "the instruction after the call is a body start, which is what separates the branch \
             from its target: the piece runs to the fragment and stops there"
        );
        assert_eq!(
            map.body_at(fragment),
            Some(&words(&[MOV_W0_ZERO, RET])[..]),
            "the branch target is a body start, holding the words there"
        );

        let runtime = TranslationRuntime::new(map);
        runtime
            .translates(start)
            .expect("a body whose branch crosses a call-site cut translates");
    }

    /// The padding an FDE range carries past its last instruction is not part
    /// of the body, and a body that keeps it cannot translate.
    ///
    /// `__set_thread_area` in a zig-built musl static binary is the case:
    /// `msr tpidr_el0, x0; mov w0, #0; ret` at `0x10106cc`, then two zero words
    /// at `0x10106d8`, and its FDE range is sixteen bytes for a twelve-byte
    /// function because the symbol's `st_size` is zero and the range is the only
    /// extent it has.
    #[test]
    fn a_body_does_not_carry_its_trailing_padding() {
        let code = words(&[MOV_W0_ZERO, RET, 0, 0]);
        assert_eq!(
            trim_trailing_zero_words(&code),
            &words(&[MOV_W0_ZERO, RET])[..],
            "the zero words after the return are padding, not body"
        );
        assert_eq!(
            trim_trailing_zero_words(&words(&[MOV_W0_ZERO, RET])),
            &words(&[MOV_W0_ZERO, RET])[..],
            "a body that ends in an instruction keeps all of itself"
        );
        assert_eq!(
            trim_trailing_zero_words(&[]),
            &[][..],
            "an empty body stays empty"
        );
    }

    /// The trim must not become a truncation at the first terminator: a real
    /// fragment after a `ret` is code, and cutting there would delete the body
    /// that `envz_merge` needs.
    #[test]
    fn a_fragment_after_a_return_is_not_padding() {
        let fragment = 0x1010;
        let body = words(&[bl(0x1000, fragment), RET, NOP, NOP, MOV_W0_ZERO, RET]);
        let trimmed = trim_trailing_zero_words(&body);
        assert_eq!(
            trimmed.len(),
            body.len(),
            "a body that does not end in zero words keeps its length"
        );
        assert!(fde_range_is_a_body(trimmed), "and it is still a body");
    }

    /// An FDE range is a body when it begins with an instruction, whatever it
    /// does after that.
    ///
    /// The terminator gate this replaces dropped 88 of `busybox-static`'s 1,796
    /// FDE ranges, and one of them - `0x404964`, 856 bytes - is the body the
    /// emulator stopped at: it was refused because of `mrs x0, midr_el1` at
    /// `+0x1f0`, not because anything was wrong with where the function starts
    /// or ends.
    #[test]
    fn an_fde_range_is_a_body_when_it_begins_with_an_instruction() {
        // `mrs x0, midr_el1`, which this crate's decoder refuses.
        let refused = 0xd538_0000u32;
        assert!(
            decode(refused, 0).is_err(),
            "the word this test is built on is one the decoder refuses"
        );

        assert!(
            fde_range_is_a_body(&words(&[MOV_W0_ZERO, RET])),
            "a body that ends in a return is a body"
        );
        assert!(
            fde_range_is_a_body(&words(&[MOV_W0_ZERO, NOP, NOP])),
            "a body with no terminator is still a body: the FDE gave it its length"
        );
        assert!(
            fde_range_is_a_body(&words(&[MOV_W0_ZERO, refused, RET])),
            "a body that runs into a word the decoder refuses is still a body, and the \
             translator is what names the word"
        );
        assert!(
            !fde_range_is_a_body(&words(&[refused, MOV_W0_ZERO, RET])),
            "a range that does not begin with an instruction is not a body"
        );
        assert!(!fde_range_is_a_body(&[]), "an empty range is not a body");
        assert!(
            !fde_range_is_a_body(&[0x00, 0x00, 0x80]),
            "a range that is not whole instructions is not a body"
        );
    }
}
