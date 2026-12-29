//! Synthetic objects for tests and benchmarks.
//!
//! `#[doc(hidden)] pub` rather than a feature: a benchmark compiles against this
//! crate as an external crate, so a `#[cfg(test)]` builder is invisible to it,
//! and a feature the bench required would take the bench out of
//! `cargo bench --no-run` unless every caller remembered to enable it. A
//! `#[doc(hidden)]` module says the same thing without either cost: this is test
//! support, it is not API, and nothing in the engine calls it.
//!
//! [`image_with_a_call`] is the object most callers want: one defined function
//! that calls another and returns, which is the smallest image whose map has to
//! name a return address as a body.

use crate::guest::elf::*;

/// One `PT_LOAD` and one `PT_DYNAMIC`, a dynamic symbol table, a SysV hash, a
/// version table and an optional `.rela.dyn`/`.relr.dyn`.
///
/// The image defines one function, `add` at `0x200`, and leaves `missing`
/// undefined, which is the shape the map tests in `elf.rs` are written against.
/// `0x200` is also where the version table starts, so the code at that address is
/// the table rather than instructions: this image is for the loader and the map,
/// not for execution. Use [`image_with_a_call`] for one that runs.
pub fn build_elf(rela: &[(u64, u32, u32, u64)], relr: &[u64]) -> Vec<u8> {
    const IMAGE: usize = 0x600;
    const DYNSTR: usize = 0x0b0;
    const DYNSYM: usize = 0x100;
    const HASH: usize = 0x150;
    const RELA: usize = 0x180;
    const RELR: usize = 0x380;
    const DATA: usize = 0x400;
    const DYNAMIC: usize = 0x500;

    let mut bytes = vec![0u8; IMAGE];
    // ELF header.
    bytes[..4].copy_from_slice(&ELF_MAGIC);
    bytes[4] = ELFCLASS64;
    bytes[5] = ELFDATA2LSB;
    bytes[6] = 1; // EV_CURRENT
    bytes[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
    bytes[18..20].copy_from_slice(&EM_AARCH64.to_le_bytes());
    bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
    bytes[32..40].copy_from_slice(&(ELF_HEADER_LEN as u64).to_le_bytes());
    bytes[52..54].copy_from_slice(&(ELF_HEADER_LEN as u16).to_le_bytes());
    bytes[54..56].copy_from_slice(&(PROGRAM_HEADER_LEN as u16).to_le_bytes());
    bytes[56..58].copy_from_slice(&2u16.to_le_bytes());

    // Program headers: one PT_LOAD, one PT_DYNAMIC.
    let ph = ELF_HEADER_LEN;
    for (index, kind) in [(0usize, PT_LOAD), (1usize, PT_DYNAMIC)] {
        let at = ph + index * PROGRAM_HEADER_LEN;
        bytes[at..at + 4].copy_from_slice(&kind.to_le_bytes());
        let (offset, size) = if kind == PT_LOAD {
            (0u64, IMAGE as u64)
        } else {
            (DYNAMIC as u64, (IMAGE - DYNAMIC) as u64)
        };
        bytes[at + 8..at + 16].copy_from_slice(&offset.to_le_bytes());
        bytes[at + 16..at + 24].copy_from_slice(&offset.to_le_bytes());
        bytes[at + 32..at + 40].copy_from_slice(&size.to_le_bytes());
        bytes[at + 40..at + 48].copy_from_slice(&size.to_le_bytes());
        bytes[at + 48..at + 56].copy_from_slice(&1u64.to_le_bytes());
    }

    // .dynstr: "\0add\0data\0missing\0"
    let strings = b"\0add\0data\0missing\0libprov.so.1\0";
    bytes[DYNSTR..DYNSTR + strings.len()].copy_from_slice(strings);
    let name_add = 1u32;
    let name_missing = 10u32;
    let name_provider = 18u32;

    // .dynsym: null, `add` (defined at 0x200, 8 bytes), `missing` (undefined).
    // (name, info, section index, value, size). Section index 0 is
    // SHN_UNDEF, which is how an unresolved symbol looks.
    let symbols = [
        (0u32, 0u16, 0u16, 0u64, 0u64),
        (name_add, 0x12, 1u16, 0x200, 8),
        (name_missing, 0x10, 0u16, 0, 0),
    ];
    for (index, (name, info, section, value, size)) in symbols.iter().enumerate() {
        let at = DYNSYM + index * SYMBOL_ENTRY_LEN;
        bytes[at..at + 4].copy_from_slice(&name.to_le_bytes());
        bytes[at + 4..at + 6].copy_from_slice(&info.to_le_bytes());
        bytes[at + 6..at + 8].copy_from_slice(&section.to_le_bytes());
        bytes[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
        bytes[at + 16..at + 24].copy_from_slice(&size.to_le_bytes());
    }

    // SysV hash: one bucket, one chain entry per symbol.
    bytes[HASH..HASH + 4].copy_from_slice(&1u32.to_le_bytes());
    bytes[HASH + 4..HASH + 8].copy_from_slice(&(symbols.len() as u32).to_le_bytes());

    // .rela.dyn
    for (index, (place, kind, symbol, addend)) in rela.iter().enumerate() {
        let at = RELA + index * RELA_ENTRY_LEN;
        bytes[at..at + 8].copy_from_slice(&place.to_le_bytes());
        let info = ((*symbol as u64) << 32) | u64::from(*kind);
        bytes[at + 8..at + 16].copy_from_slice(&info.to_le_bytes());
        bytes[at + 16..at + 24].copy_from_slice(&addend.to_le_bytes());
    }
    for (index, word) in relr.iter().enumerate() {
        let at = RELR + index * 8;
        bytes[at..at + 8].copy_from_slice(&word.to_le_bytes());
    }
    // Addends that a RELR fixup reads from the place itself.
    bytes[DATA..DATA + 8].copy_from_slice(&0x40u64.to_le_bytes());
    bytes[DATA + 8..DATA + 16].copy_from_slice(&0x48u64.to_le_bytes());
    bytes[DATA + 16..DATA + 24].copy_from_slice(&0x50u64.to_le_bytes());
    bytes[DATA + 24..DATA + 32].copy_from_slice(&0x58u64.to_le_bytes());

    // .gnu.version: one u16 per symbol; symbol 2 carries version 2, which
    // the version-need table below says comes from libprov.so.1.
    const VERSYM: usize = 0x200;
    const VERNEED: usize = 0x220;
    for (index, version) in [1u16, 1, 2].iter().enumerate() {
        let at = VERSYM + index * 2;
        bytes[at..at + 2].copy_from_slice(&version.to_le_bytes());
    }
    // Elf64_Verneed { version, cnt, file, aux, next }
    bytes[VERNEED..VERNEED + 2].copy_from_slice(&1u16.to_le_bytes());
    bytes[VERNEED + 2..VERNEED + 4].copy_from_slice(&1u16.to_le_bytes());
    bytes[VERNEED + 4..VERNEED + 8].copy_from_slice(&name_provider.to_le_bytes());
    bytes[VERNEED + 8..VERNEED + 12].copy_from_slice(&(VERNEED_ENTRY_LEN as u32).to_le_bytes());
    bytes[VERNEED + 12..VERNEED + 16].copy_from_slice(&0u32.to_le_bytes());
    // Elf64_Vernaux { hash, flags, other, name, next }
    let aux = VERNEED + VERNEED_ENTRY_LEN;
    bytes[aux..aux + 2].copy_from_slice(&0u16.to_le_bytes());
    bytes[aux + 4..aux + 6].copy_from_slice(&2u16.to_le_bytes());
    bytes[aux + 6..aux + 8].copy_from_slice(&2u16.to_le_bytes());
    bytes[aux + 8..aux + 12].copy_from_slice(&name_provider.to_le_bytes());
    bytes[aux + 12..aux + 16].copy_from_slice(&0u32.to_le_bytes());

    // PT_DYNAMIC
    let mut at = DYNAMIC;
    let push = |tag: i64, value: u64, at: &mut usize, bytes: &mut Vec<u8>| {
        bytes[*at..*at + 8].copy_from_slice(&tag.to_le_bytes());
        bytes[*at + 8..*at + 16].copy_from_slice(&value.to_le_bytes());
        *at += DYNAMIC_ENTRY_LEN;
    };
    push(DT_HASH, HASH as u64, &mut at, &mut bytes);
    push(DT_STRTAB, DYNSTR as u64, &mut at, &mut bytes);
    push(DT_SYMTAB, DYNSYM as u64, &mut at, &mut bytes);
    push(DT_STRSZ, strings.len() as u64, &mut at, &mut bytes);
    push(DT_SYMENT, SYMBOL_ENTRY_LEN as u64, &mut at, &mut bytes);
    push(DT_VERSYM, VERSYM as u64, &mut at, &mut bytes);
    push(DT_VERNEED, VERNEED as u64, &mut at, &mut bytes);
    push(DT_VERNEEDNUM, 1, &mut at, &mut bytes);
    if !rela.is_empty() {
        push(DT_RELA, RELA as u64, &mut at, &mut bytes);
        push(
            DT_RELASZ,
            (rela.len() * RELA_ENTRY_LEN) as u64,
            &mut at,
            &mut bytes,
        );
        push(DT_RELAENT, RELA_ENTRY_LEN as u64, &mut at, &mut bytes);
    }
    if !relr.is_empty() {
        push(DT_RELR, RELR as u64, &mut at, &mut bytes);
        push(DT_RELRSZ, (relr.len() * 8) as u64, &mut at, &mut bytes);
        push(DT_RELRENT, 8, &mut at, &mut bytes);
    }
    push(DT_NULL, 0, &mut at, &mut bytes);
    bytes
}

/// The image `build_elf` produces, patched into one whose function calls
/// another and returns.
///
/// `build_elf` gives one defined symbol at `0x200`, and `0x200` is where the
/// version table lives, so the caller moves to `0x300` and a second symbol is
/// added at `0x340`. Both sit in the image's free range, inside the one
/// `PT_LOAD`, and the hash's symbol count and the version table are extended
/// to match, which is what makes the loader see two functions.
pub fn image_with_a_call() -> Vec<u8> {
    const DYNSTR: usize = 0x0b0;
    const DYNSYM: usize = 0x100;
    const CALLER: usize = 0x300;
    const CALLEE: usize = 0x340;
    const SYMBOL_ENTRY: usize = 24;

    let mut bytes = build_elf(&[], &[]);
    // "callee" follows the existing strings, at offset 32.
    let name = b"callee\0";
    bytes[DYNSTR + 32..DYNSTR + 32 + name.len()].copy_from_slice(name);
    // `add` becomes the caller: its address moves to 0x300 and its size grows
    // to sixteen bytes, which is one region before the split and two after
    // it.
    let caller_symbol = DYNSYM + SYMBOL_ENTRY;
    bytes[caller_symbol + 8..caller_symbol + 16].copy_from_slice(&(CALLER as u64).to_le_bytes());
    bytes[caller_symbol + 16..caller_symbol + 24].copy_from_slice(&16u64.to_le_bytes());
    // The third symbol, which `build_elf` leaves undefined as `missing`, is
    // reused as `callee`: the symbol table ends where the hash table starts,
    // so there is no room for a fourth entry. This image is built for these
    // tests only, and the undefined-symbol case has its own image.
    let callee_symbol = DYNSYM + 2 * SYMBOL_ENTRY;
    bytes[callee_symbol..callee_symbol + 4].copy_from_slice(&32u32.to_le_bytes());
    bytes[callee_symbol + 4..callee_symbol + 6].copy_from_slice(&0x12u16.to_le_bytes());
    bytes[callee_symbol + 6..callee_symbol + 8].copy_from_slice(&1u16.to_le_bytes());
    bytes[callee_symbol + 8..callee_symbol + 16].copy_from_slice(&(CALLEE as u64).to_le_bytes());
    bytes[callee_symbol + 16..callee_symbol + 24].copy_from_slice(&8u64.to_le_bytes());
    // The string table's declared size has to cover the name just appended,
    // or the loader refuses the symbol table.
    const DYNAMIC: usize = 0x500;
    const DT_NULL: u64 = 0;
    const DT_STRSZ: u64 = 10;
    let mut at = DYNAMIC;
    while at < 0x600 {
        let tag = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        if tag == DT_NULL {
            break;
        }
        if tag == DT_STRSZ {
            let size = (32 + name.len()) as u64;
            bytes[at + 8..at + 16].copy_from_slice(&size.to_le_bytes());
            break;
        }
        at += 16;
    }

    // stp x29, x30, [sp, #-16]!; bl callee; ldp x29, x30, [sp], #16; ret
    let caller: [u32; 4] = [0xa9bf_7bfd, 0x9400_000f, 0xa8c1_7bfd, 0xd65f_03c0];
    for (index, word) in caller.iter().enumerate() {
        let at = CALLER + index * 4;
        bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    // movz x0, #123; ret
    let callee: [u32; 2] = [0xd280_0f60, 0xd65f_03c0];
    for (index, word) in callee.iter().enumerate() {
        let at = CALLEE + index * 4;
        bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    bytes
}
