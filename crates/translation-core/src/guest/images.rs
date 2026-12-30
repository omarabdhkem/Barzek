//! Executable fixtures: small ARM64 shared objects the tests and the
//! command-line tool load through the real loader.
//!
//! `#[doc(hidden)] pub` for the same reason `proxy_bridge::fixtures` is: this is
//! test support, not API, and nothing in the engine calls it. What makes these
//! images different from the loader fixtures next door is that every function in
//! them is instructions the translator can lower, so an image here can be run
//! rather than only mapped.
//!
//! The object is one `PT_LOAD` covering the whole file, one dynamic symbol
//! table and one section header table, with the functions in `.text` at `0x200`
//! and their names in `.dynstr`. [`image`] has no data segment;
//! [`constant_image`] adds eight bytes of guest data and a function that reads
//! them through its own address, which is what a library reading its own
//! constant means.

/// Guest address of `add x0, x0, x1; ret`.
pub const ADD: u64 = 0x200;
/// Guest address of `str x0, [sp, #-16]!; mov x0, #0; ldr x0, [sp], #16; ret`.
///
/// The store and the load are what make this a stack test rather than an
/// argument test: `x0` is cleared between them, so the value can only come back
/// if it went to guest memory and returned.
pub const STACK_ROUND_TRIP: u64 = 0x208;
/// Guest address of `mov x0, sp; ret`.
pub const SP_PROBE: u64 = 0x218;
/// Guest address of `adr x0, #0x560; ldr x0, [x0]; ret` in [`constant_image`]:
/// the function that reads this object's own eight bytes of data.
pub const LOAD_CONST: u64 = 0x220;
/// Where [`constant_image`] keeps those eight bytes.
pub const CONSTANT_OFFSET: usize = 0x780;
/// Guest address of `bl add; ret`: a function that calls another.
///
/// Every other function here is a leaf, so a translation of one of them never
/// reaches the call lowering, the return-address dispatch or a fault site for a
/// body that falls off its end. This one does, which is what `--same-bytes`
/// needs to exercise the path the runtime actually takes.
pub const CALLS_ADD: u64 = 0x230;
/// Guest address of `ldr x0, [x0]; ret`: a function that reads the address it
/// is handed, so a caller can make it fault by handing it one that is not
/// mapped. Every other function here either touches nothing or touches its own
/// stack, which is why none of them could drive the tool's fault path.
pub const LOAD_WORD: u64 = 0x240;

const FILE_LEN: usize = 0x800;
const DYNSTR: usize = 0x420;
const DYNSYM: usize = 0x340;
const SHSTRTAB: usize = 0x500;
const SECTION_HEADERS: usize = 0x600;
const TEXT: usize = 0x200;

const ADD_WORDS: [u32; 2] = [0x8b01_0000, 0xd65f_03c0];
const STACK_WORDS: [u32; 4] = [0xf81f_0fe0, 0xd280_0000, 0xf841_07e0, 0xd65f_03c0];
const SP_WORDS: [u32; 2] = [0x9100_03e0, 0xd65f_03c0];
const LOAD_CONST_WORDS: [u32; 3] = [0x1000_2b00, 0xf940_0000, 0xd65f_03c0];
// `str x30, [sp, #-16]!; bl add; ldr x30, [sp], #16; ret`. The save and restore
// are not decoration: a `bl` whose return address is the `ret` itself makes that
// `ret` jump to itself, which is a step-budget fault rather than a call.
// `bl add` sits at 0x234: (0x200 - 0x234) / 4 = -13.
const CALLS_ADD_WORDS: [u32; 4] = [0xf81f_0ffe, 0x97ff_fff3, 0xf841_07fe, 0xd65f_03c0];
const LOAD_WORD_WORDS: [u32; 2] = [0xf940_0000, 0xd65f_03c0];

/// An object defining `add`, `stack_round_trip` and `sp_probe`.
pub fn image() -> Vec<u8> {
    build(None)
}

/// The same object as a **static executable**: `ET_EXEC`, with its one
/// `PT_LOAD` and every symbol at `EXECUTABLE_BASE` rather than at zero.
///
/// This is the shape a distribution's static binary has - linked for fixed
/// addresses, with no dynamic section - and the loader must place it at those
/// addresses rather than rebasing it into a window. The fixture proves the
/// placement by its symbol addresses: if the loader rebased it, every address
/// would be the window base plus the linked value instead of the value.
pub fn executable_image() -> Vec<u8> {
    let mut image = build(None);
    put_u16(&mut image, 16, 2); // ET_EXEC
    put_u64(&mut image, 24, EXECUTABLE_BASE + TEXT as u64); // e_entry
    put_u64(&mut image, 80, EXECUTABLE_BASE); // p_vaddr
    put_u64(&mut image, 88, EXECUTABLE_BASE); // p_paddr
    for index in 0..7 {
        let entry = DYNSYM + index * 24;
        let value = u64::from_le_bytes(image[entry + 8..entry + 16].try_into().unwrap());
        if value != 0 {
            image[entry + 8..entry + 16].copy_from_slice(&(EXECUTABLE_BASE + value).to_le_bytes());
        }
    }
    // Every address in a linked image moves together: the sections' own
    // addresses as well as the symbols', because the loader finds `.dynsym` and
    // `.dynstr` through the section headers' `sh_addr`.
    for index in 0..5 {
        let entry = SECTION_HEADERS + index * 64;
        let address = u64::from_le_bytes(image[entry + 16..entry + 24].try_into().unwrap());
        if address != 0 {
            image[entry + 16..entry + 24]
                .copy_from_slice(&(EXECUTABLE_BASE + address).to_le_bytes());
        }
    }
    image
}

/// Where [`executable_image`]'s segments and symbols are linked.
pub const EXECUTABLE_BASE: u64 = 0x40_0000;

/// An object defining `add`, `stack_round_trip`, `sp_probe` and `load_const`,
/// with `value` in its data at [`CONSTANT_OFFSET`].
///
/// Two of these with two different values are the two libraries of the step-3
/// test: each reads its own constant, out of its own image, at its own address.
pub fn constant_image(value: u64) -> Vec<u8> {
    build(Some(value))
}

fn build(constant: Option<u64>) -> Vec<u8> {
    let mut image = vec![0u8; FILE_LEN];
    image[..4].copy_from_slice(b"\x7fELF");
    image[4] = 2; // ELFCLASS64
    image[5] = 1; // ELFDATA2LSB
    image[6] = 1; // EV_CURRENT
    put_u16(&mut image, 16, 3); // ET_DYN
    put_u16(&mut image, 18, 183); // EM_AARCH64
    put_u32(&mut image, 20, 1); // EV_CURRENT
    put_u64(&mut image, 24, TEXT as u64); // e_entry
    put_u64(&mut image, 32, 64); // e_phoff
    put_u64(&mut image, 40, SECTION_HEADERS as u64); // e_shoff
    put_u16(&mut image, 52, 64); // e_ehsize
    put_u16(&mut image, 54, 56); // e_phentsize
    put_u16(&mut image, 56, 1); // e_phnum
    put_u16(&mut image, 58, 64); // e_shentsize
    put_u16(&mut image, 60, 5); // e_shnum
    put_u16(&mut image, 62, 4); // e_shstrndx

    // One PT_LOAD: the whole file, at offset zero, so a guest address is a file
    // offset and the image can be mapped at the loader's base as it stands.
    put_u32(&mut image, 64, 1); // p_type = PT_LOAD
    put_u32(&mut image, 68, 5); // p_flags = R|X; the data is read, never written
    put_u64(&mut image, 72, 0); // p_offset
    put_u64(&mut image, 80, 0); // p_vaddr
    put_u64(&mut image, 88, 0); // p_paddr
    put_u64(&mut image, 96, FILE_LEN as u64); // p_filesz
    put_u64(&mut image, 104, FILE_LEN as u64); // p_memsz
    put_u64(&mut image, 112, 0x1000); // p_align

    put_words(&mut image, ADD as usize, &ADD_WORDS);
    put_words(&mut image, STACK_ROUND_TRIP as usize, &STACK_WORDS);
    put_words(&mut image, SP_PROBE as usize, &SP_WORDS);
    put_words(&mut image, CALLS_ADD as usize, &CALLS_ADD_WORDS);
    put_words(&mut image, LOAD_WORD as usize, &LOAD_WORD_WORDS);
    let mut text_end = LOAD_WORD as usize + LOAD_WORD_WORDS.len() * 4;

    let mut strings = b"\0add\0stack_round_trip\0sp_probe\0calls_add\0load_word\0".to_vec();
    let mut symbols = vec![
        (0u32, 0u64, 0u64),
        (1, ADD, ADD_WORDS.len() as u64 * 4),
        (5, STACK_ROUND_TRIP, STACK_WORDS.len() as u64 * 4),
        (22, SP_PROBE, SP_WORDS.len() as u64 * 4),
        (31, CALLS_ADD, CALLS_ADD_WORDS.len() as u64 * 4),
        (41, LOAD_WORD, LOAD_WORD_WORDS.len() as u64 * 4),
    ];
    if let Some(value) = constant {
        put_words(&mut image, LOAD_CONST as usize, &LOAD_CONST_WORDS);
        put_u64(&mut image, CONSTANT_OFFSET, value);
        symbols.push((
            strings.len() as u32,
            LOAD_CONST,
            LOAD_CONST_WORDS.len() as u64 * 4,
        ));
        strings.extend_from_slice(b"load_const\0");
        text_end = text_end.max(LOAD_CONST as usize + LOAD_CONST_WORDS.len() * 4);
    }
    image[DYNSTR..DYNSTR + strings.len()].copy_from_slice(&strings);

    // Null entry, then one defined global function per symbol.
    for (index, (name, value, size)) in symbols.iter().copied().enumerate() {
        let base = DYNSYM + index * 24;
        put_u32(&mut image, base, name);
        if name != 0 {
            image[base + 4] = 0x12; // STB_GLOBAL | STT_FUNC
        }
        put_u16(&mut image, base + 6, 1); // st_shndx = .text
        put_u64(&mut image, base + 8, value);
        put_u64(&mut image, base + 16, size);
    }

    let section_names = b"\0.text\0.dynsym\0.dynstr\0.shstrtab\0";
    image[SHSTRTAB..SHSTRTAB + section_names.len()].copy_from_slice(section_names);
    write_section(&mut image, 1, 1, 1, 6, TEXT, text_end - TEXT, 0, 4, 0);
    write_section(
        &mut image,
        2,
        7,
        11,
        2,
        DYNSYM,
        symbols.len() * 24,
        3,
        8,
        24,
    );
    write_section(&mut image, 3, 15, 3, 2, DYNSTR, strings.len(), 0, 1, 0);
    write_section(
        &mut image,
        4,
        23,
        3,
        0,
        SHSTRTAB,
        section_names.len(),
        0,
        1,
        0,
    );
    image
}

fn put_words(image: &mut [u8], offset: usize, words: &[u32]) {
    for (index, word) in words.iter().enumerate() {
        put_u32(image, offset + index * 4, *word);
    }
}

#[allow(clippy::too_many_arguments)]
fn write_section(
    image: &mut [u8],
    index: usize,
    name: u32,
    kind: u32,
    flags: u64,
    offset: usize,
    size: usize,
    link: u32,
    alignment: u64,
    entry_size: u64,
) {
    let base = SECTION_HEADERS + index * 64;
    put_u32(image, base, name);
    put_u32(image, base + 4, kind);
    put_u64(image, base + 8, flags);
    // The loader reads a section's guest address, not its file offset, so for an
    // object linked at zero the two are the same number and both are written.
    put_u64(image, base + 16, offset as u64); // sh_addr
    put_u64(image, base + 24, offset as u64); // sh_offset
    put_u64(image, base + 32, size as u64);
    put_u32(image, base + 40, link);
    put_u64(image, base + 48, alignment);
    put_u64(image, base + 56, entry_size);
}

fn put_u16(image: &mut [u8], offset: usize, value: u16) {
    image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(image: &mut [u8], offset: usize, value: u32) {
    image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(image: &mut [u8], offset: usize, value: u64) {
    image[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}
