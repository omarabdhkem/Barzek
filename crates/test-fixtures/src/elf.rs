//! Minimal ELF64 AArch64 object builder used by the mock ROM fixtures.

const ELF_HEADER_SIZE: u64 = 64;
const PROGRAM_HEADER_SIZE: u64 = 56;
const SECTION_HEADER_SIZE: u64 = 64;
const PROGRAM_HEADER_COUNT: u64 = 2;
const SECTION_COUNT: u64 = 5;

const ET_DYN: u16 = 3;
const EM_AARCH64: u16 = 183;

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

const SHT_DYNSYM: u32 = 11;
const SHT_STRTAB: u32 = 3;
const SHT_DYNAMIC: u32 = 6;

const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_STRTAB: u64 = 5;
const DT_SYMTAB: u64 = 6;
const DT_STRSZ: u64 = 10;
const DT_SYMENT: u64 = 11;
const DT_SONAME: u64 = 14;

const SHSTRTAB: &[u8] = b"\0.dynsym\0.dynstr\0.dynamic\0.shstrtab\0";
const DYN_ENTRY_SIZE: u64 = 16;
const SYM_ENTRY_SIZE: u64 = 24;

/// Build a small but structurally valid little-endian ELF64 shared object for
/// AArch64 with a dynamic section containing `DT_SONAME` and all `DT_NEEDED`
/// entries.
///
/// The result can be parsed by ELF tooling and `rom-analyzer`: it has a valid
/// header, `PT_LOAD` and `PT_DYNAMIC` program headers, `.dynsym`, `.dynstr`,
/// `.dynamic`, and `.shstrtab` sections.
pub fn build_minimal_aarch64_elf(soname: &str, needed: &[&str]) -> Vec<u8> {
    let mut dynstr = vec![0_u8];
    let soname_offset = append_cstr(&mut dynstr, soname);
    let needed_offsets: Vec<u64> = needed
        .iter()
        .map(|library| append_cstr(&mut dynstr, library))
        .collect();
    while dynstr.len() % 8 != 0 {
        dynstr.push(0);
    }

    // A null symbol followed by one empty symbol keeps `.dynsym` valid.
    let dynsym = vec![0_u8; SYM_ENTRY_SIZE as usize * 2];

    let phoff = ELF_HEADER_SIZE;
    let shoff = phoff + PROGRAM_HEADER_SIZE * PROGRAM_HEADER_COUNT;
    let payload_offset = shoff + SECTION_HEADER_SIZE * SECTION_COUNT;

    let dynsym_offset = payload_offset;
    let dynstr_offset = dynsym_offset + dynsym.len() as u64;
    let dynamic_offset = dynstr_offset + dynstr.len() as u64;

    let mut dynamic = Vec::new();
    push_dynamic(&mut dynamic, DT_SONAME, soname_offset);
    for offset in needed_offsets {
        push_dynamic(&mut dynamic, DT_NEEDED, offset);
    }
    push_dynamic(&mut dynamic, DT_STRTAB, dynstr_offset);
    push_dynamic(&mut dynamic, DT_SYMTAB, dynsym_offset);
    push_dynamic(&mut dynamic, DT_STRSZ, dynstr.len() as u64);
    push_dynamic(&mut dynamic, DT_SYMENT, SYM_ENTRY_SIZE);
    push_dynamic(&mut dynamic, DT_NULL, 0);

    let dynamic_size = dynamic.len() as u64;
    let shstrtab_offset = dynamic_offset + dynamic_size;
    let total_size = shstrtab_offset + SHSTRTAB.len() as u64;

    let mut bytes = Vec::with_capacity(total_size as usize);

    // ELF64 header.
    bytes.extend_from_slice(b"\x7fELF");
    bytes.extend_from_slice(&[2, 1, 1, 0]); // ELFCLASS64, ELFDATA2LSB, EV_CURRENT, ELFOSABI_NONE
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&ET_DYN.to_le_bytes());
    bytes.extend_from_slice(&EM_AARCH64.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u64.to_le_bytes());
    bytes.extend_from_slice(&phoff.to_le_bytes());
    bytes.extend_from_slice(&shoff.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&(ELF_HEADER_SIZE as u16).to_le_bytes());
    bytes.extend_from_slice(&(PROGRAM_HEADER_SIZE as u16).to_le_bytes());
    bytes.extend_from_slice(&(PROGRAM_HEADER_COUNT as u16).to_le_bytes());
    bytes.extend_from_slice(&(SECTION_HEADER_SIZE as u16).to_le_bytes());
    bytes.extend_from_slice(&(SECTION_COUNT as u16).to_le_bytes());
    bytes.extend_from_slice(&4_u16.to_le_bytes()); // e_shstrndx

    // PT_LOAD covering the entire image at virtual address zero.
    let load_flags = PF_R | PF_W | PF_X;
    push_program_header(
        &mut bytes, PT_LOAD, load_flags, 0, 0, 0, total_size, total_size, 0x1000,
    );

    // PT_DYNAMIC pointing at the dynamic entries.
    push_program_header(
        &mut bytes,
        PT_DYNAMIC,
        PF_R | PF_W,
        dynamic_offset,
        dynamic_offset,
        dynamic_offset,
        dynamic_size,
        dynamic_size,
        8,
    );

    // Section 0: null section header.
    bytes.extend_from_slice(&[0_u8; SECTION_HEADER_SIZE as usize]);

    // Section 1: .dynsym.
    let mut section = [0_u8; SECTION_HEADER_SIZE as usize];
    section[0..4].copy_from_slice(&1_u32.to_le_bytes());
    section[4..8].copy_from_slice(&SHT_DYNSYM.to_le_bytes());
    section[8..16].copy_from_slice(&2_u64.to_le_bytes());
    section[16..24].copy_from_slice(&dynsym_offset.to_le_bytes());
    section[24..32].copy_from_slice(&dynsym_offset.to_le_bytes());
    section[32..40].copy_from_slice(&(dynsym.len() as u64).to_le_bytes());
    section[40..44].copy_from_slice(&2_u32.to_le_bytes());
    section[44..48].copy_from_slice(&1_u32.to_le_bytes());
    section[48..56].copy_from_slice(&8_u64.to_le_bytes());
    section[56..64].copy_from_slice(&SYM_ENTRY_SIZE.to_le_bytes());
    bytes.extend_from_slice(&section);

    // Section 2: .dynstr.
    let mut section = [0_u8; SECTION_HEADER_SIZE as usize];
    section[0..4].copy_from_slice(&9_u32.to_le_bytes());
    section[4..8].copy_from_slice(&SHT_STRTAB.to_le_bytes());
    section[8..16].copy_from_slice(&2_u64.to_le_bytes());
    section[16..24].copy_from_slice(&dynstr_offset.to_le_bytes());
    section[24..32].copy_from_slice(&dynstr_offset.to_le_bytes());
    section[32..40].copy_from_slice(&(dynstr.len() as u64).to_le_bytes());
    section[48..56].copy_from_slice(&1_u64.to_le_bytes());
    bytes.extend_from_slice(&section);

    // Section 3: .dynamic.
    let mut section = [0_u8; SECTION_HEADER_SIZE as usize];
    section[0..4].copy_from_slice(&17_u32.to_le_bytes());
    section[4..8].copy_from_slice(&SHT_DYNAMIC.to_le_bytes());
    section[8..16].copy_from_slice(&3_u64.to_le_bytes());
    section[16..24].copy_from_slice(&dynamic_offset.to_le_bytes());
    section[24..32].copy_from_slice(&dynamic_offset.to_le_bytes());
    section[32..40].copy_from_slice(&dynamic_size.to_le_bytes());
    section[40..44].copy_from_slice(&2_u32.to_le_bytes());
    section[48..56].copy_from_slice(&8_u64.to_le_bytes());
    section[56..64].copy_from_slice(&DYN_ENTRY_SIZE.to_le_bytes());
    bytes.extend_from_slice(&section);

    // Section 4: .shstrtab.
    let mut section = [0_u8; SECTION_HEADER_SIZE as usize];
    section[0..4].copy_from_slice(&26_u32.to_le_bytes());
    section[4..8].copy_from_slice(&SHT_STRTAB.to_le_bytes());
    section[16..24].copy_from_slice(&shstrtab_offset.to_le_bytes());
    section[24..32].copy_from_slice(&shstrtab_offset.to_le_bytes());
    section[32..40].copy_from_slice(&(SHSTRTAB.len() as u64).to_le_bytes());
    section[48..56].copy_from_slice(&1_u64.to_le_bytes());
    bytes.extend_from_slice(&section);

    debug_assert_eq!(bytes.len() as u64, payload_offset);
    bytes.extend_from_slice(&dynsym);
    bytes.extend_from_slice(&dynstr);
    bytes.extend_from_slice(&dynamic);
    bytes.extend_from_slice(SHSTRTAB);

    debug_assert_eq!(bytes.len() as u64, total_size);
    bytes
}

fn append_cstr(table: &mut Vec<u8>, value: &str) -> u64 {
    let offset = table.len() as u64;
    table.extend_from_slice(value.as_bytes());
    table.push(0);
    offset
}

fn push_dynamic(buffer: &mut Vec<u8>, tag: u64, value: u64) {
    buffer.extend_from_slice(&tag.to_le_bytes());
    buffer.extend_from_slice(&value.to_le_bytes());
}

#[allow(clippy::too_many_arguments)]
fn push_program_header(
    buffer: &mut Vec<u8>,
    header_type: u32,
    flags: u32,
    offset: u64,
    virtual_address: u64,
    physical_address: u64,
    file_size: u64,
    memory_size: u64,
    alignment: u64,
) {
    buffer.extend_from_slice(&header_type.to_le_bytes());
    buffer.extend_from_slice(&flags.to_le_bytes());
    buffer.extend_from_slice(&offset.to_le_bytes());
    buffer.extend_from_slice(&virtual_address.to_le_bytes());
    buffer.extend_from_slice(&physical_address.to_le_bytes());
    buffer.extend_from_slice(&file_size.to_le_bytes());
    buffer.extend_from_slice(&memory_size.to_le_bytes());
    buffer.extend_from_slice(&alignment.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::build_minimal_aarch64_elf;

    #[test]
    fn builds_aarch64_elf_header() {
        let elf = build_minimal_aarch64_elf("libsample.so", &["libc.so"]);
        assert_eq!(&elf[..4], b"\x7fELF");
        assert_eq!(elf[4], 2); // ELFCLASS64
        assert_eq!(elf[5], 1); // little endian
        assert_eq!(u16::from_le_bytes([elf[18], elf[19]]), 183); // EM_AARCH64
    }
}
