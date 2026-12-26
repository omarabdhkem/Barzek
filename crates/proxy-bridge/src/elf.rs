//! Minimal ARM64 ELF shared-library loader.
//!
//! Supported input: little-endian ELF64, `ET_DYN`, `EM_AARCH64`, with at
//! least one `PT_LOAD` segment and a dynamic symbol table (`.dynsym` /
//! `.dynstr`, located through `PT_DYNAMIC` or section headers). Relocations are
//! applied for the types listed in [`apply_rela_table`]; every other type is
//! refused by name. TLS, constructors, and dependency resolution are not
//! implemented: the guest image is treated as data and never executed
//! directly.
//!
//! The loaded image lives in ordinary anonymous Rust memory (read/write,
//! never executable), preserving W^X. Translated code is the only executable
//! memory and is produced by [`translation_core`].

use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;
use translation_core::code_cache::ElfDigest;

/// ELF machine identifier for AArch64 (`EM_AARCH64`).
pub const EM_AARCH64: u16 = 183;
/// ELF type for shared objects (`ET_DYN`).
pub const ET_DYN: u16 = 3;

const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELF_HEADER_LEN: usize = 64;
const PROGRAM_HEADER_LEN: usize = 56;
const SECTION_HEADER_LEN: usize = 64;
const DYNAMIC_ENTRY_LEN: usize = 16;
const SYMBOL_ENTRY_LEN: usize = 24;

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_DYNSYM: u32 = 11;
const SHN_UNDEF: u16 = 0;

const DT_NULL: i64 = 0;
const DT_NEEDED: i64 = 1;
const DT_PLTRELSZ: i64 = 2;
const DT_HASH: i64 = 4;
const DT_STRTAB: i64 = 5;
const DT_SYMTAB: i64 = 6;
const DT_RELA: i64 = 7;
const DT_RELASZ: i64 = 8;
const DT_RELAENT: i64 = 9;
const DT_STRSZ: i64 = 10;
const DT_SYMENT: i64 = 11;
const DT_PLTREL: i64 = 20;
const DT_JMPREL: i64 = 23;
const DT_RELRSZ: i64 = 35;
const DT_RELR: i64 = 36;
const DT_RELRENT: i64 = 37;
const DT_VERSYM: i64 = 0x6fff_fff0;
const DT_VERNEED: i64 = 0x6fff_fffe;
const DT_VERNEEDNUM: i64 = 0x6fff_ffff;

/// Size of one `Elf64_Verneed` entry.
const VERNEED_ENTRY_LEN: usize = 16;
/// Size of one `Elf64_Vernaux` entry.
const VERNAUX_ENTRY_LEN: usize = 16;

/// Size of one `Elf64_Rela` entry.
const RELA_ENTRY_LEN: usize = 24;
/// `DT_PLTREL` value meaning the PLT relocations are `Elf64_Rela`.
const DT_RELA_KIND: u64 = 7;

/// `S + A`, an absolute 64-bit pointer to a symbol in this object.
const R_AARCH64_ABS64: u32 = 257;
/// `S`, a `.got` slot for a symbol in this object.
const R_AARCH64_GLOB_DAT: u32 = 1025;
/// `S`, a `.got.plt` slot, bound at load time.
const R_AARCH64_JUMP_SLOT: u32 = 1026;
/// `B + A`, the load base plus the addend.
const R_AARCH64_RELATIVE: u32 = 1027;
/// Refused: needs a thread pointer, which is v1.1 M3.
const R_AARCH64_TLS_TPREL64: u32 = 1030;
/// Refused: the addend is a guest resolver function.
const R_AARCH64_IRELATIVE: u32 = 1032;

/// Upper bound for a mapped guest image. Loaded libraries are untrusted input.
const MAX_IMAGE_SIZE: usize = 256 * 1024 * 1024;

/// Errors returned while loading or inspecting a guest ELF image.
#[derive(Debug, Error)]
pub enum ElfError {
    /// The ELF file could not be read from disk.
    #[error("failed to read {path}: {source}")]
    Io {
        /// Path that failed to read.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The file is structurally invalid for the supported ELF subset.
    #[error("invalid ELF image: {0}")]
    Malformed(String),
    /// The file is a valid ELF but outside the supported subset.
    #[error("unsupported ELF image: {0}")]
    Unsupported(String),
    /// The requested symbol was not found in the dynamic symbol table.
    #[error("symbol `{0}` was not found")]
    SymbolNotFound(String),
    /// The symbol exists but does not have a usable code size.
    #[error("symbol `{0}` has no usable code size")]
    SymbolWithoutCode(String),
}

/// One resolved function symbol from the guest image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    /// Symbol name as recorded in the dynamic string table.
    pub name: String,
    /// Absolute host-mapped address of the symbol in the loaded image.
    pub address: u64,
    /// Symbol size in bytes, as recorded by ELF metadata.
    pub size: u64,
}

/// A loaded ARM64 shared object, owned by the bridge.
///
/// The image is mapped into ordinary anonymous memory (not executable). It is
/// used as a source for symbol lookup and code bytes for translation.
pub struct LoadedLibrary {
    elf_digest: ElfDigest,
    image: Box<[u8]>,
    base: u64,
    symbol_table: usize,
    string_table: usize,
    string_table_size: usize,
    symbol_count: usize,
}

impl std::fmt::Debug for LoadedLibrary {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LoadedLibrary")
            .field("base", &format_args!("0x{:x}", self.base))
            .field("image_len", &self.image.len())
            .field("symbol_count", &self.symbol_count)
            .finish()
    }
}

impl LoadedLibrary {
    /// Read and map an ARM64 shared object from disk.
    ///
    /// # Errors
    ///
    /// Returns [`ElfError`] when the file cannot be read or is not a supported
    /// ARM64 shared object.
    pub fn load(path: &Path) -> Result<Self, ElfError> {
        // Cap the read before allocating: a hostile library file must not be
        // able to make the host read it whole and find out afterwards.
        let len = std::fs::metadata(path)
            .map_err(|source| ElfError::Io {
                path: path.to_path_buf(),
                source,
            })?
            .len();
        if len > MAX_IMAGE_SIZE as u64 {
            return Err(ElfError::Unsupported(format!(
                "file of {len} bytes exceeds the {MAX_IMAGE_SIZE}-byte limit"
            )));
        }
        let mut bytes = Vec::with_capacity(len as usize);
        std::io::Read::read_to_end(
            &mut std::fs::File::open(path).map_err(|source| ElfError::Io {
                path: path.to_path_buf(),
                source,
            })?,
            &mut bytes,
        )
        .map_err(|source| ElfError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if bytes.len() > MAX_IMAGE_SIZE {
            return Err(ElfError::Unsupported(format!(
                "file of {} bytes exceeds the {MAX_IMAGE_SIZE}-byte limit",
                bytes.len()
            )));
        }
        Self::from_bytes(&bytes)
    }

    /// Map an in-memory ARM64 shared object.
    ///
    /// # Errors
    ///
    /// Returns [`ElfError`] when the bytes are malformed or outside the
    /// supported ARM64 shared-object subset.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ElfError> {
        let elf_digest = ElfDigest::from_elf(bytes);
        let header = Header::parse(bytes)?;

        let mut loads = Vec::new();
        let mut dynamic = None;
        for index in 0..header.program_header_count {
            let entry_offset = index
                .checked_mul(header.program_header_entry_size)
                .ok_or_else(|| ElfError::Malformed("program header offset overflow".into()))?;
            let offset = header
                .program_header_offset
                .checked_add(entry_offset)
                .ok_or_else(|| ElfError::Malformed("program header offset overflow".into()))?;
            let entry = bytes
                .get(offset..offset + PROGRAM_HEADER_LEN)
                .ok_or_else(|| ElfError::Malformed("program header is outside the file".into()))?;
            let kind = u32_at(entry, 0)?;
            match kind {
                PT_LOAD => {
                    let file_offset = usize_at(entry, 8)?;
                    let virtual_address = u64_at(entry, 16)?;
                    let file_size = usize_at(entry, 32)?;
                    let memory_size = usize_at(entry, 40)?;
                    let alignment = u64_at(entry, 48)?;
                    loads.push(LoadSegment {
                        file_offset,
                        virtual_address,
                        file_size,
                        memory_size,
                        alignment,
                    });
                }
                PT_DYNAMIC => {
                    dynamic = Some(LoadSegment {
                        file_offset: usize_at(entry, 8)?,
                        virtual_address: u64_at(entry, 16)?,
                        file_size: usize_at(entry, 32)?,
                        memory_size: usize_at(entry, 40)?,
                        alignment: u64_at(entry, 48)?,
                    });
                }
                _ => {}
            }
        }

        if loads.is_empty() {
            return Err(ElfError::Unsupported("no PT_LOAD segments".into()));
        }

        let mut image_len = 0usize;
        for segment in &loads {
            if segment.file_size > segment.memory_size {
                return Err(ElfError::Malformed(
                    "PT_LOAD file size exceeds memory size".into(),
                ));
            }
            let file_end = segment
                .file_offset
                .checked_add(segment.file_size)
                .ok_or_else(|| ElfError::Malformed("PT_LOAD file range overflow".into()))?;
            if file_end > bytes.len() {
                return Err(ElfError::Malformed(
                    "PT_LOAD file range is outside the file".into(),
                ));
            }
            if segment.alignment > 1
                && segment.virtual_address % segment.alignment
                    != segment.file_offset as u64 % segment.alignment
            {
                return Err(ElfError::Malformed(
                    "PT_LOAD offset and address are not congruent modulo alignment".into(),
                ));
            }
            let memory_end = usize::try_from(segment.virtual_address)
                .ok()
                .and_then(|start| start.checked_add(segment.memory_size))
                .ok_or_else(|| ElfError::Unsupported("PT_LOAD address is too large".into()))?;
            image_len = image_len.max(memory_end);
        }
        if image_len > MAX_IMAGE_SIZE {
            return Err(ElfError::Unsupported(format!(
                "guest image of {image_len} bytes exceeds the {MAX_IMAGE_SIZE}-byte limit"
            )));
        }

        let mut image = vec![0u8; image_len];
        for segment in &loads {
            let start = usize::try_from(segment.virtual_address)
                .map_err(|_| ElfError::Unsupported("PT_LOAD address is too large".into()))?;
            image[start..start + segment.file_size].copy_from_slice(
                &bytes[segment.file_offset..segment.file_offset + segment.file_size],
            );
        }
        let base = image.as_ptr() as u64;

        let dynamic_entries = match dynamic {
            Some(segment) => DynamicEntries::parse(bytes, &segment)?,
            None => DynamicEntries::default(),
        };
        let sections = SectionHeaders::parse(bytes, &header)?;

        let symbol_table = dynamic_entries
            .symbol_table
            .or(sections.dynamic_symbol_table)
            .ok_or_else(|| {
                ElfError::Unsupported(
                    "no dynamic symbol table (DT_SYMTAB or .dynsym) was found".into(),
                )
            })?;
        let string_table = dynamic_entries
            .string_table
            .or(sections.dynamic_string_table)
            .ok_or_else(|| {
                ElfError::Unsupported(
                    "no dynamic string table (DT_STRTAB or .dynstr) was found".into(),
                )
            })?;
        let string_table_size = dynamic_entries
            .string_table_size
            .or(sections.dynamic_string_table_size)
            .ok_or_else(|| ElfError::Unsupported("dynamic string table size is unknown".into()))?;
        let symbol_count = match dynamic_entries.hash_table {
            Some(hash_address) => {
                let offset = guest_address_to_offset(hash_address, &image)?;
                // SysV hash header: nbucket (u32), nchain (u32). nchain is
                // the number of dynamic symbols.
                u32_at(&image, offset + 4)? as usize
            }
            None => sections.dynamic_symbol_count.ok_or_else(|| {
                ElfError::Unsupported(
                    "dynamic symbol count is unknown (no DT_HASH and no .dynsym section)".into(),
                )
            })?,
        };

        let symbol_table = guest_address_to_offset(symbol_table, &image)?;
        let string_table = guest_address_to_offset(string_table, &image)?;
        let symbol_table_bytes = symbol_count
            .checked_mul(SYMBOL_ENTRY_LEN)
            .ok_or_else(|| ElfError::Malformed("symbol table size overflow".into()))?;
        let symbol_table_end = symbol_table
            .checked_add(symbol_table_bytes)
            .ok_or_else(|| ElfError::Malformed("symbol table range overflow".into()))?;
        if symbol_table_end > image.len() {
            return Err(ElfError::Malformed(
                "dynamic symbol table is outside the loaded image".into(),
            ));
        }
        let string_table_end = string_table
            .checked_add(string_table_size)
            .ok_or_else(|| ElfError::Malformed("string table range overflow".into()))?;
        if string_table_end > image.len() {
            return Err(ElfError::Malformed(
                "dynamic string table is outside the loaded image".into(),
            ));
        }

        let version_sources =
            version_need_sources(&image, &dynamic_entries, string_table, string_table_size)?;
        let version_symbols = dynamic_entries
            .version_symbols
            .map(|address| guest_address_to_offset(address, &image))
            .transpose()?;

        apply_relocations(
            &mut image,
            base,
            &dynamic_entries,
            RelocationTables {
                symbol_table,
                symbol_count,
                string_table,
                string_table_size,
                version_symbols,
                version_sources: &version_sources,
            },
        )?;

        Ok(Self {
            elf_digest,
            image: image.into_boxed_slice(),
            base,
            symbol_table,
            string_table,
            string_table_size,
            symbol_count,
        })
    }

    /// Return the SHA-256 digest of the ELF bytes this image was loaded from.
    pub fn elf_digest(&self) -> ElfDigest {
        self.elf_digest
    }

    /// Base address of the mapped image in host memory.
    pub fn base(&self) -> u64 {
        self.base
    }

    /// Look up an exported function symbol by name.
    ///
    /// # Errors
    ///
    /// Returns [`ElfError::SymbolNotFound`] when no matching defined dynamic
    /// symbol exists.
    pub fn symbol(&self, name: &str) -> Result<Symbol, ElfError> {
        for index in 0..self.symbol_count {
            let entry = self.symbol_table + index * SYMBOL_ENTRY_LEN;
            let name_offset = u32_at(&self.image, entry)? as usize;
            if name_offset == 0 {
                continue;
            }
            let candidate = c_string_at(
                &self.image,
                self.string_table,
                self.string_table_size,
                name_offset,
            )?;
            if candidate != name.as_bytes() {
                continue;
            }
            let section = u16_at(&self.image, entry + 6)?;
            if section == SHN_UNDEF {
                continue;
            }
            let address = u64_at(&self.image, entry + 8)?;
            let size = u64_at(&self.image, entry + 16)?;
            let address = self.base.checked_add(address).ok_or_else(|| {
                ElfError::Malformed("symbol address overflows the address space".into())
            })?;
            return Ok(Symbol {
                name: name.to_owned(),
                address,
                size,
            });
        }
        Err(ElfError::SymbolNotFound(name.to_owned()))
    }

    /// Return the ARM64 code bytes for a resolved symbol.
    ///
    /// # Errors
    ///
    /// Returns [`ElfError`] when the symbol has no usable size or its range is
    /// outside the loaded image.
    pub fn code_for(&self, symbol: &Symbol) -> Result<&[u8], ElfError> {
        if symbol.size == 0 {
            return Err(ElfError::SymbolWithoutCode(symbol.name.clone()));
        }
        let offset = symbol
            .address
            .checked_sub(self.base)
            .and_then(|offset| usize::try_from(offset).ok())
            .ok_or_else(|| ElfError::Malformed("symbol address is outside the image".into()))?;
        let size = usize::try_from(symbol.size)
            .map_err(|_| ElfError::Malformed("symbol size is too large".into()))?;
        let end = offset
            .checked_add(size)
            .ok_or_else(|| ElfError::Malformed("symbol range overflow".into()))?;
        self.image
            .get(offset..end)
            .ok_or_else(|| ElfError::Malformed("symbol code is outside the image".into()))
    }
}

/// Cheap check used by `isSupported`: does `path` look like an ARM64 ELF
/// shared object? Reads only the ELF header.
pub fn is_supported(path: &Path) -> bool {
    let mut header = [0u8; ELF_HEADER_LEN];
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return false,
    };
    use std::io::Read;
    match file.read_exact(&mut header) {
        Ok(()) => Header::parse(&header).is_ok(),
        Err(_) => false,
    }
}

struct LoadSegment {
    file_offset: usize,
    virtual_address: u64,
    file_size: usize,
    memory_size: usize,
    alignment: u64,
}

struct Header {
    program_header_offset: usize,
    program_header_entry_size: usize,
    program_header_count: usize,
    section_header_offset: usize,
    section_header_entry_size: usize,
    section_header_count: usize,
}

impl Header {
    fn parse(bytes: &[u8]) -> Result<Self, ElfError> {
        if bytes.len() < ELF_HEADER_LEN {
            return Err(ElfError::Malformed("ELF header is truncated".into()));
        }
        if bytes[..4] != ELF_MAGIC {
            return Err(ElfError::Malformed("bad ELF magic".into()));
        }
        if bytes[4] != ELFCLASS64 {
            return Err(ElfError::Unsupported("only ELF64 is supported".into()));
        }
        if bytes[5] != ELFDATA2LSB {
            return Err(ElfError::Unsupported(
                "only little-endian ELF is supported".into(),
            ));
        }
        let kind = u16_at(bytes, 16)?;
        if kind != ET_DYN {
            return Err(ElfError::Unsupported(format!(
                "only ET_DYN shared objects are supported (e_type = {kind})"
            )));
        }
        let machine = u16_at(bytes, 18)?;
        if machine != EM_AARCH64 {
            return Err(ElfError::Unsupported(format!(
                "only EM_AARCH64 is supported (e_machine = {machine})"
            )));
        }
        let program_header_entry_size = u16_at(bytes, 54)? as usize;
        if program_header_entry_size < PROGRAM_HEADER_LEN {
            return Err(ElfError::Malformed(
                "program header entries are too small".into(),
            ));
        }
        Ok(Self {
            program_header_offset: usize_at(bytes, 32)?,
            program_header_entry_size,
            program_header_count: u16_at(bytes, 56)? as usize,
            section_header_offset: usize_at(bytes, 40)?,
            section_header_entry_size: u16_at(bytes, 58)? as usize,
            section_header_count: u16_at(bytes, 60)? as usize,
        })
    }
}

#[derive(Default)]
struct DynamicEntries {
    symbol_table: Option<u64>,
    string_table: Option<u64>,
    string_table_size: Option<usize>,
    hash_table: Option<u64>,
    rela_table: Option<u64>,
    rela_size: Option<usize>,
    jump_table: Option<u64>,
    jump_size: Option<usize>,
    plt_relocation_kind: Option<u64>,
    relr_table: Option<u64>,
    relr_size: Option<usize>,
    version_symbols: Option<u64>,
    version_needs: Option<u64>,
    version_need_count: Option<usize>,
    needed: Vec<usize>,
}

impl DynamicEntries {
    fn parse(bytes: &[u8], segment: &LoadSegment) -> Result<Self, ElfError> {
        let mut entries = Self::default();
        let end = segment
            .file_offset
            .checked_add(segment.file_size)
            .ok_or_else(|| ElfError::Malformed("PT_DYNAMIC range overflow".into()))?;
        if end > bytes.len() {
            return Err(ElfError::Malformed("PT_DYNAMIC is outside the file".into()));
        }
        let mut offset = segment.file_offset;
        while offset + DYNAMIC_ENTRY_LEN <= end {
            let tag = i64_at(bytes, offset)?;
            let value = u64_at(bytes, offset + 8)?;
            match tag {
                DT_NULL => break,
                DT_SYMTAB => entries.symbol_table = Some(value),
                DT_STRTAB => entries.string_table = Some(value),
                DT_STRSZ => {
                    entries.string_table_size = Some(usize::try_from(value).map_err(|_| {
                        ElfError::Malformed("DT_STRSZ does not fit in usize".into())
                    })?)
                }
                DT_SYMENT => {
                    if value as usize != SYMBOL_ENTRY_LEN {
                        return Err(ElfError::Unsupported(format!(
                            "DT_SYMENT of {value} is not {SYMBOL_ENTRY_LEN}"
                        )));
                    }
                }
                DT_HASH => entries.hash_table = Some(value),
                DT_RELA => entries.rela_table = Some(value),
                DT_RELASZ => {
                    entries.rela_size = Some(usize::try_from(value).map_err(|_| {
                        ElfError::Malformed("DT_RELASZ does not fit in usize".into())
                    })?)
                }
                DT_RELAENT => {
                    if value as usize != RELA_ENTRY_LEN {
                        return Err(ElfError::Unsupported(format!(
                            "DT_RELAENT of {value} is not {RELA_ENTRY_LEN}"
                        )));
                    }
                }
                DT_JMPREL => entries.jump_table = Some(value),
                DT_PLTRELSZ => {
                    entries.jump_size = Some(usize::try_from(value).map_err(|_| {
                        ElfError::Malformed("DT_PLTRELSZ does not fit in usize".into())
                    })?)
                }
                DT_PLTREL => entries.plt_relocation_kind = Some(value),
                DT_RELR => entries.relr_table = Some(value),
                DT_RELRSZ => {
                    entries.relr_size = Some(usize::try_from(value).map_err(|_| {
                        ElfError::Malformed("DT_RELRSZ does not fit in usize".into())
                    })?)
                }
                DT_VERSYM => entries.version_symbols = Some(value),
                DT_VERNEED => entries.version_needs = Some(value),
                DT_VERNEEDNUM => {
                    entries.version_need_count = Some(usize::try_from(value).map_err(|_| {
                        ElfError::Malformed("DT_VERNEEDNUM does not fit in usize".into())
                    })?)
                }
                DT_NEEDED => {
                    entries.needed.push(usize::try_from(value).map_err(|_| {
                        ElfError::Malformed("DT_NEEDED does not fit in usize".into())
                    })?)
                }
                DT_RELRENT if value != 8 => {
                    return Err(ElfError::Unsupported(format!(
                        "DT_RELRENT of {value} is not 8"
                    )));
                }
                DT_RELRENT => {}
                _ => {}
            }
            offset += DYNAMIC_ENTRY_LEN;
        }
        Ok(entries)
    }
}

/// The symbol table facts a relocation needs, gathered once.
#[derive(Clone, Copy)]
struct RelocationTables<'a> {
    symbol_table: usize,
    symbol_count: usize,
    string_table: usize,
    string_table_size: usize,
    /// Offset of `.gnu.version` in the image, one `u16` per dynamic symbol.
    version_symbols: Option<usize>,
    /// `(version index, soname)` pairs from `.gnu.version_r`.
    version_sources: &'a [(u16, String)],
}

impl RelocationTables<'_> {
    /// The object an imported symbol was expected from, when the version-need
    /// table names one.
    fn import_source(&self, image: &[u8], symbol_index: usize) -> Option<&str> {
        let symbols = self.version_symbols?;
        let version = u16_at(image, symbols.checked_add(symbol_index * 2)?).ok()? & 0x7fff;
        self.version_sources
            .iter()
            .find(|(index, _)| *index == version)
            .map(|(_, soname)| soname.as_str())
    }
}

/// Apply every relocation table the object carries, or refuse.
///
/// The loader copies `PT_LOAD` segments verbatim, so a shared object's pointer
/// words are still the file's zeros until this runs. Skipping a fixup is never
/// safe: a zero `.got` slot is an address that jumps nowhere, so an unknown
/// type is an error that names the type, the offset and the symbol.
fn apply_relocations(
    image: &mut [u8],
    base: u64,
    dynamic: &DynamicEntries,
    tables: RelocationTables,
) -> Result<(), ElfError> {
    if let (Some(table), Some(size)) = (dynamic.rela_table, dynamic.rela_size) {
        apply_rela_table(image, base, table, size, tables)?;
    }
    if let (Some(table), Some(size)) = (dynamic.jump_table, dynamic.jump_size) {
        match dynamic.plt_relocation_kind {
            Some(DT_RELA_KIND) | None => apply_rela_table(image, base, table, size, tables)?,
            Some(other) => {
                return Err(ElfError::Unsupported(format!(
                    "DT_PLTREL of {other} is not Elf64_Rela ({DT_RELA_KIND})"
                )));
            }
        }
    }
    if let (Some(table), Some(size)) = (dynamic.relr_table, dynamic.relr_size) {
        apply_relr_table(image, base, table, size)?;
    }
    Ok(())
}

/// Read `.gnu.version_r` and return `(version index, soname)` for every
/// imported version.
///
/// This is what lets a refusal say which object a symbol was expected from.
/// The versions themselves are not enforced: two objects exporting the same
/// name at different versions are not distinguished here.
fn version_need_sources(
    image: &[u8],
    dynamic: &DynamicEntries,
    string_table: usize,
    string_table_size: usize,
) -> Result<Vec<(u16, String)>, ElfError> {
    let mut sources = Vec::new();
    let (Some(table), Some(count)) = (dynamic.version_needs, dynamic.version_need_count) else {
        return Ok(sources);
    };
    let mut entry = guest_address_to_offset(table, image)?;
    for _ in 0..count {
        if entry + VERNEED_ENTRY_LEN > image.len() {
            return Err(ElfError::Malformed(
                "version-need entry is outside the loaded image".into(),
            ));
        }
        let file = u32_at(image, entry + 4)? as usize;
        let aux_offset = u32_at(image, entry + 8)? as usize;
        let next = u32_at(image, entry + 12)? as usize;
        let soname =
            String::from_utf8_lossy(c_string_at(image, string_table, string_table_size, file)?)
                .into_owned();
        let mut aux = entry
            .checked_add(aux_offset)
            .ok_or_else(|| ElfError::Malformed("version-need aux offset overflow".into()))?;
        loop {
            if aux + VERNAUX_ENTRY_LEN > image.len() {
                return Err(ElfError::Malformed(
                    "version-need aux entry is outside the loaded image".into(),
                ));
            }
            let other = u16_at(image, aux + 6)?;
            sources.push((other & 0x7fff, soname.clone()));
            let aux_next = u32_at(image, aux + 12)? as usize;
            if aux_next == 0 {
                break;
            }
            aux = aux
                .checked_add(aux_next)
                .ok_or_else(|| ElfError::Malformed("version-need aux chain overflow".into()))?;
        }
        if next == 0 {
            break;
        }
        entry = entry
            .checked_add(next)
            .ok_or_else(|| ElfError::Malformed("version-need chain overflow".into()))?;
    }
    Ok(sources)
}

/// Apply one `Elf64_Rela` table: `.rela.dyn` or `.rela.plt`.
fn apply_rela_table(
    image: &mut [u8],
    base: u64,
    table: u64,
    size: usize,
    tables: RelocationTables,
) -> Result<(), ElfError> {
    if !size.is_multiple_of(RELA_ENTRY_LEN) {
        return Err(ElfError::Malformed(format!(
            "relocation table size {size} is not a multiple of {RELA_ENTRY_LEN}"
        )));
    }
    let start = guest_address_to_offset(table, image)?;
    let end = start
        .checked_add(size)
        .ok_or_else(|| ElfError::Malformed("relocation table range overflow".into()))?;
    if end > image.len() {
        return Err(ElfError::Malformed(
            "relocation table is outside the loaded image".into(),
        ));
    }

    for index in 0..size / RELA_ENTRY_LEN {
        let entry = start + index * RELA_ENTRY_LEN;
        let offset = u64_at(image, entry)?;
        let info = u64_at(image, entry + 8)?;
        let addend = u64_at(image, entry + 16)?;
        let kind = (info & 0xffff_ffff) as u32;
        let symbol_index = (info >> 32) as u32;
        let place = relocation_place(image, offset, kind)?;

        let value = match kind {
            R_AARCH64_RELATIVE => base.checked_add(addend).ok_or_else(|| {
                ElfError::Malformed("relative relocation overflows the address space".into())
            })?,
            R_AARCH64_ABS64 => {
                let symbol = relocation_symbol_address(image, base, tables, symbol_index, offset)?;
                symbol.checked_add(addend).ok_or_else(|| {
                    ElfError::Malformed("absolute relocation overflows the address space".into())
                })?
            }
            R_AARCH64_GLOB_DAT | R_AARCH64_JUMP_SLOT => {
                relocation_symbol_address(image, base, tables, symbol_index, offset)?
            }
            R_AARCH64_TLS_TPREL64 => {
                let symbol = relocation_symbol_name(image, tables, symbol_index, offset)?;
                return Err(ElfError::Unsupported(format!(
                    "unsupported relocation R_AARCH64_TLS_TPREL64 ({kind}) for symbol `{symbol}` at offset 0x{offset:x}"
                )));
            }
            R_AARCH64_IRELATIVE => {
                let symbol = relocation_symbol_name(image, tables, symbol_index, offset)?;
                return Err(ElfError::Unsupported(format!(
                    "unsupported relocation R_AARCH64_IRELATIVE ({kind}) for symbol `{symbol}` at offset 0x{offset:x}"
                )));
            }
            other => {
                let symbol = relocation_symbol_name(image, tables, symbol_index, offset)?;
                return Err(ElfError::Unsupported(format!(
                    "unsupported relocation type {other} for symbol `{symbol}` at offset 0x{offset:x}"
                )));
            }
        };
        image[place..place + 8].copy_from_slice(&value.to_le_bytes());
    }
    Ok(())
}

/// Apply a `.relr.dyn` table, whose entries are packed `R_AARCH64_RELATIVE`
/// fixups: a plain word is one place, a word with the low bit set is a bitmap
/// over the 63 places that follow the previous one.
fn apply_relr_table(image: &mut [u8], base: u64, table: u64, size: usize) -> Result<(), ElfError> {
    if !size.is_multiple_of(8) {
        return Err(ElfError::Malformed(format!(
            "RELR table size {size} is not a multiple of 8"
        )));
    }
    let start = guest_address_to_offset(table, image)?;
    let end = start
        .checked_add(size)
        .ok_or_else(|| ElfError::Malformed("RELR table range overflow".into()))?;
    if end > image.len() {
        return Err(ElfError::Malformed(
            "RELR table is outside the loaded image".into(),
        ));
    }

    let mut next_place: u64 = 0;
    for index in 0..size / 8 {
        let entry = u64_at(image, start + index * 8)?;
        if entry & 1 == 0 {
            write_relative(image, base, entry)?;
            next_place = entry
                .checked_add(8)
                .ok_or_else(|| ElfError::Malformed("RELR place overflow".into()))?;
            continue;
        }
        let mut bits = entry >> 1;
        let mut place = next_place;
        while bits != 0 {
            if bits & 1 == 1 {
                write_relative(image, base, place)?;
            }
            bits >>= 1;
            place = place
                .checked_add(8)
                .ok_or_else(|| ElfError::Malformed("RELR place overflow".into()))?;
        }
        next_place = place;
    }
    Ok(())
}

/// Write `base + word at place` into place, which is what a RELATIVE fixup is.
fn write_relative(image: &mut [u8], base: u64, offset: u64) -> Result<(), ElfError> {
    let place = relocation_place(image, offset, R_AARCH64_RELATIVE)?;
    let addend = u64_at(image, place)?;
    let value = base.checked_add(addend).ok_or_else(|| {
        ElfError::Malformed("relative relocation overflows the address space".into())
    })?;
    image[place..place + 8].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

/// Validate the place a fixup writes to and return its offset in the image.
fn relocation_place(image: &[u8], offset: u64, kind: u32) -> Result<usize, ElfError> {
    if !offset.is_multiple_of(8) {
        return Err(ElfError::Malformed(format!(
            "relocation type {kind} at offset 0x{offset:x} is not 8-byte aligned"
        )));
    }
    let place = guest_address_to_offset(offset, image)?;
    let end = place
        .checked_add(8)
        .ok_or_else(|| ElfError::Malformed("relocation place overflow".into()))?;
    if end > image.len() {
        return Err(ElfError::Malformed(format!(
            "relocation type {kind} at offset 0x{offset:x} writes outside the loaded image"
        )));
    }
    Ok(place)
}

/// The name a relocation's symbol index refers to, for refusal messages.
///
/// A refusal that gives only the type and the offset leaves the reader to index
/// the dynamic symbol table by hand, and for the named types below the symbol is
/// the whole question: which import could not be applied. Symbol index 0 is the
/// null symbol, which names nothing; it is reported as `<none>` rather than
/// silently omitted, so every refusal says what it had to work with.
fn relocation_symbol_name(
    image: &[u8],
    tables: RelocationTables,
    symbol_index: u32,
    offset: u64,
) -> Result<String, ElfError> {
    if symbol_index == 0 {
        return Ok("<none>".into());
    }
    let index = symbol_index as usize;
    if index >= tables.symbol_count {
        return Err(ElfError::Malformed(format!(
            "relocation at offset 0x{offset:x} names symbol {index}, outside the dynamic symbol table"
        )));
    }
    let entry = tables.symbol_table + index * SYMBOL_ENTRY_LEN;
    let name_offset = u32_at(image, entry)? as usize;
    let name = c_string_at(
        image,
        tables.string_table,
        tables.string_table_size,
        name_offset,
    )?;
    Ok(String::from_utf8_lossy(name).into_owned())
}

/// Resolve a relocation's symbol to an address in this image.
///
/// A symbol this object does not define has no address: `DT_NEEDED` is not
/// resolved, so binding it to zero would be the silent wrong answer this
/// milestone exists to remove.
fn relocation_symbol_address(
    image: &[u8],
    base: u64,
    tables: RelocationTables,
    symbol_index: u32,
    offset: u64,
) -> Result<u64, ElfError> {
    if symbol_index == 0 {
        return Ok(0);
    }
    let index = symbol_index as usize;
    if index >= tables.symbol_count {
        return Err(ElfError::Malformed(format!(
            "relocation at offset 0x{offset:x} names symbol {index}, outside the dynamic symbol table"
        )));
    }
    let entry = tables.symbol_table + index * SYMBOL_ENTRY_LEN;
    let name_offset = u32_at(image, entry)? as usize;
    let name = c_string_at(
        image,
        tables.string_table,
        tables.string_table_size,
        name_offset,
    )?;
    let section = u16_at(image, entry + 6)?;
    if section == SHN_UNDEF {
        let name = String::from_utf8_lossy(name);
        let wanted = tables
            .import_source(image, index)
            .map(|soname| format!(", needed from {soname}"))
            .unwrap_or_default();
        return Err(ElfError::Unsupported(format!(
            "undefined symbol `{name}`{wanted}, at relocation offset 0x{offset:x}"
        )));
    }
    let value = u64_at(image, entry + 8)?;
    base.checked_add(value)
        .ok_or_else(|| ElfError::Malformed("symbol address overflows the address space".into()))
}

#[derive(Default)]
struct SectionHeaders {
    dynamic_symbol_table: Option<u64>,
    dynamic_symbol_count: Option<usize>,
    dynamic_string_table: Option<u64>,
    dynamic_string_table_size: Option<usize>,
}

impl SectionHeaders {
    fn parse(bytes: &[u8], header: &Header) -> Result<Self, ElfError> {
        let mut sections = Self::default();
        if header.section_header_offset == 0
            || header.section_header_count == 0
            || header.section_header_entry_size < SECTION_HEADER_LEN
        {
            return Ok(sections);
        }

        let mut string_table_section = None;
        for index in 0..header.section_header_count {
            let entry_offset = index
                .checked_mul(header.section_header_entry_size)
                .ok_or_else(|| ElfError::Malformed("section header offset overflow".into()))?;
            let offset = header
                .section_header_offset
                .checked_add(entry_offset)
                .ok_or_else(|| ElfError::Malformed("section header offset overflow".into()))?;
            let entry = bytes
                .get(offset..offset + SECTION_HEADER_LEN)
                .ok_or_else(|| ElfError::Malformed("section header is outside the file".into()))?;
            let kind = u32_at(entry, 4)?;
            if kind == SHT_DYNSYM {
                sections.dynamic_symbol_table = Some(u64_at(entry, 16)?);
                let size = usize_at(entry, 32)?;
                sections.dynamic_symbol_count = Some(size / SYMBOL_ENTRY_LEN);
                string_table_section = Some(u32_at(entry, 40)? as usize);
            }
        }

        if let Some(index) = string_table_section {
            let entry_offset = index
                .checked_mul(header.section_header_entry_size)
                .ok_or_else(|| ElfError::Malformed("section header offset overflow".into()))?;
            let offset = header
                .section_header_offset
                .checked_add(entry_offset)
                .ok_or_else(|| ElfError::Malformed("section header offset overflow".into()))?;
            let entry = bytes
                .get(offset..offset + SECTION_HEADER_LEN)
                .ok_or_else(|| ElfError::Malformed("section header is outside the file".into()))?;
            if u32_at(entry, 4)? == SHT_STRTAB {
                sections.dynamic_string_table = Some(u64_at(entry, 16)?);
                sections.dynamic_string_table_size = Some(usize_at(entry, 32)?);
            }
        }
        Ok(sections)
    }
}

fn guest_address_to_offset(address: u64, image: &[u8]) -> Result<usize, ElfError> {
    // The image is mapped at guest virtual address 0, so a guest address is
    // also its offset into the image. The host base pointer is only used to
    // turn st_value entries into absolute Symbol addresses.
    let offset = usize::try_from(address)
        .map_err(|_| ElfError::Malformed("guest address is too large".into()))?;
    if offset >= image.len() {
        return Err(ElfError::Malformed(
            "guest address is outside the loaded image".into(),
        ));
    }
    Ok(offset)
}

fn c_string_at(
    image: &[u8],
    table: usize,
    table_size: usize,
    offset: usize,
) -> Result<&[u8], ElfError> {
    if offset >= table_size {
        return Err(ElfError::Malformed(
            "symbol name offset is outside the string table".into(),
        ));
    }
    let start = table
        .checked_add(offset)
        .ok_or_else(|| ElfError::Malformed("string table offset overflow".into()))?;
    let end = table
        .checked_add(table_size)
        .ok_or_else(|| ElfError::Malformed("string table range overflow".into()))?;
    let bytes = image
        .get(start..end)
        .ok_or_else(|| ElfError::Malformed("string table is outside the image".into()))?;
    let terminator = bytes
        .iter()
        .position(|&byte| byte == 0)
        .ok_or_else(|| ElfError::Malformed("symbol name is not NUL-terminated".into()))?;
    Ok(&bytes[..terminator])
}

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, ElfError> {
    let bytes = field(bytes, offset, 2)?;
    Ok(u16::from_le_bytes(
        bytes.try_into().expect("two-byte field"),
    ))
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, ElfError> {
    let bytes = field(bytes, offset, 4)?;
    Ok(u32::from_le_bytes(
        bytes.try_into().expect("four-byte field"),
    ))
}

fn u64_at(bytes: &[u8], offset: usize) -> Result<u64, ElfError> {
    let bytes = field(bytes, offset, 8)?;
    Ok(u64::from_le_bytes(
        bytes.try_into().expect("eight-byte field"),
    ))
}

fn i64_at(bytes: &[u8], offset: usize) -> Result<i64, ElfError> {
    let bytes = field(bytes, offset, 8)?;
    Ok(i64::from_le_bytes(
        bytes.try_into().expect("eight-byte field"),
    ))
}

fn usize_at(bytes: &[u8], offset: usize) -> Result<usize, ElfError> {
    usize::try_from(u64_at(bytes, offset)?)
        .map_err(|_| ElfError::Malformed("value does not fit in usize".into()))
}

fn field(bytes: &[u8], offset: usize, len: usize) -> Result<&[u8], ElfError> {
    let end = offset
        .checked_add(len)
        .ok_or_else(|| ElfError::Malformed("field offset overflow".into()))?;
    bytes
        .get(offset..end)
        .ok_or_else(|| ElfError::Malformed("field is outside the file".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_a_file_larger_than_the_image_limit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("huge.so");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_IMAGE_SIZE as u64 + 1).unwrap();
        let error = LoadedLibrary::load(&path).expect_err("an oversized file must be refused");
        let message = error.to_string();
        assert!(
            message.contains("exceeds the") && message.contains("limit"),
            "the error must name the limit, got `{message}`"
        );
    }

    #[test]
    fn rejects_non_elf_input() {
        let error = LoadedLibrary::from_bytes(b"not an elf").unwrap_err();
        assert!(matches!(error, ElfError::Malformed(_)));
    }

    #[test]
    fn rejects_wrong_machine() {
        let mut header = [0u8; ELF_HEADER_LEN];
        header[..4].copy_from_slice(&ELF_MAGIC);
        header[4] = ELFCLASS64;
        header[5] = ELFDATA2LSB;
        header[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
        header[18..20].copy_from_slice(&62u16.to_le_bytes()); // EM_X86_64
        header[54..56].copy_from_slice(&(PROGRAM_HEADER_LEN as u16).to_le_bytes());
        let error = LoadedLibrary::from_bytes(&header).unwrap_err();
        assert!(matches!(error, ElfError::Unsupported(_)));
    }

    /// Build a minimal ARM64 shared object with relocation tables.
    ///
    /// `rela` entries are `(place, type, symbol index, addend)`; `relr` is the
    /// raw `.relr.dyn` words. Everything is at virtual address equal to its
    /// file offset, and one `PT_LOAD` covers the whole image.
    fn build_elf(rela: &[(u64, u32, u32, u64)], relr: &[u64]) -> Vec<u8> {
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

    /// Read a word at an image-relative offset. The fixture maps virtual
    /// addresses equal to file offsets, so a place is its own image index.
    fn word_at_offset(library: &LoadedLibrary, offset: usize) -> u64 {
        u64::from_le_bytes(library.image[offset..offset + 8].try_into().unwrap())
    }

    #[test]
    fn applies_the_four_supported_relocation_types() {
        const DATA: u64 = 0x400;
        let bytes = build_elf(
            &[
                (DATA, R_AARCH64_RELATIVE, 0, 0x40),
                (DATA + 8, R_AARCH64_ABS64, 1, 0x10),
                (DATA + 16, R_AARCH64_GLOB_DAT, 1, 0),
                (DATA + 24, R_AARCH64_JUMP_SLOT, 1, 0),
            ],
            &[],
        );
        let library = LoadedLibrary::from_bytes(&bytes).expect("the object must load");
        let base = library.base();
        assert_eq!(
            word_at_offset(&library, DATA as usize),
            base + 0x40,
            "RELATIVE writes the base plus its addend"
        );
        assert_eq!(
            word_at_offset(&library, DATA as usize + 8),
            base + 0x200 + 0x10,
            "ABS64 writes the symbol address plus its addend"
        );
        assert_eq!(
            word_at_offset(&library, DATA as usize + 16),
            base + 0x200,
            "GLOB_DAT writes the symbol address"
        );
        assert_eq!(
            word_at_offset(&library, DATA as usize + 24),
            base + 0x200,
            "JUMP_SLOT writes the symbol address"
        );
    }

    #[test]
    fn applies_a_relr_bitmap() {
        const DATA: u64 = 0x400;
        // First word: one place at DATA with its addend stored in the place.
        // Second word: bitmap setting bits 0 and 2, which are DATA+8 and DATA+24.
        let bitmap = 1u64 | (1 << 1) | (1 << 3);
        let bytes = build_elf(&[], &[DATA, bitmap]);
        let library = LoadedLibrary::from_bytes(&bytes).expect("the object must load");
        let base = library.base();
        assert_eq!(word_at_offset(&library, DATA as usize), base + 0x40);
        assert_eq!(word_at_offset(&library, DATA as usize + 8), base + 0x48);
        assert_eq!(
            word_at_offset(&library, DATA as usize + 16),
            0x50,
            "bit 1 is clear"
        );
        assert_eq!(word_at_offset(&library, DATA as usize + 24), base + 0x58);
    }

    #[test]
    fn refuses_tls_relocations_by_name() {
        let bytes = build_elf(&[(0x400, R_AARCH64_TLS_TPREL64, 1, 0)], &[]);
        let message = LoadedLibrary::from_bytes(&bytes).unwrap_err().to_string();
        assert!(
            message.contains("R_AARCH64_TLS_TPREL64 (1030)") && message.contains("0x400"),
            "the error must name the type and the offset, got `{message}`"
        );
        assert!(
            message.contains("`add`"),
            "the error must name the symbol the relocation applies to, got `{message}`"
        );
    }

    #[test]
    fn refuses_irelative_by_name() {
        let bytes = build_elf(&[(0x400, R_AARCH64_IRELATIVE, 2, 0x200)], &[]);
        let message = LoadedLibrary::from_bytes(&bytes).unwrap_err().to_string();
        assert!(
            message.contains("R_AARCH64_IRELATIVE (1032)") && message.contains("0x400"),
            "the error must name the type and the offset, got `{message}`"
        );
        assert!(
            message.contains("`missing`"),
            "the error must name the symbol the relocation applies to, got `{message}`"
        );
    }

    #[test]
    fn refuses_an_unnamed_relocation_without_inventing_a_symbol() {
        let bytes = build_elf(&[(0x400, R_AARCH64_IRELATIVE, 0, 0x200)], &[]);
        let message = LoadedLibrary::from_bytes(&bytes).unwrap_err().to_string();
        assert!(
            message.contains("`<none>`"),
            "a null symbol must be reported as none rather than omitted, got `{message}`"
        );
    }

    #[test]
    fn refuses_an_undefined_symbol_rather_than_binding_zero() {
        let bytes = build_elf(&[(0x400, R_AARCH64_GLOB_DAT, 2, 0)], &[]);
        let message = LoadedLibrary::from_bytes(&bytes).unwrap_err().to_string();
        assert!(
            message.contains("`missing`"),
            "the error must name the symbol, got `{message}`"
        );
        assert!(
            message.contains("needed from libprov.so.1"),
            "the error must name the object the import was expected from, got `{message}`"
        );
    }

    #[test]
    fn refuses_an_unknown_relocation_type() {
        let bytes = build_elf(&[(0x400, 9999, 2, 0)], &[]);
        let message = LoadedLibrary::from_bytes(&bytes).unwrap_err().to_string();
        assert!(
            message.contains("9999") && message.contains("0x400"),
            "the error must name the type and the offset, got `{message}`"
        );
        assert!(
            message.contains("`missing`"),
            "the generic refusal must name the symbol too, got `{message}`"
        );
    }

    #[test]
    fn is_supported_rejects_missing_files() {
        assert!(!is_supported(Path::new("/nonexistent/library.so")));
    }
}
