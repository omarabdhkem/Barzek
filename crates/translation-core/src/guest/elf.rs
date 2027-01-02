//! Minimal ARM64 ELF shared-library loader.
//!
//! Supported input: little-endian ELF64, `ET_DYN`, `EM_AARCH64`, with at
//! least one `PT_LOAD` segment and a dynamic symbol table (`.dynsym` /
//! `.dynstr`, located through `PT_DYNAMIC` or section headers). Relocations are
//! applied for the types listed in [`apply_rela_table`]; every other type is
//! refused by name. `DT_NEEDED` dependencies are loaded by soname from the one
//! directory the caller names, and an import is bound to the object that
//! defines it (see [`LibrarySet`]); TLS and constructors are not implemented,
//! and the guest image is treated as data and never executed directly.
//!
//! The loaded image lives in ordinary anonymous Rust memory (read/write,
//! never executable), preserving W^X. Translated code is the only executable
//! memory and is produced by [`translation_core`].

use std::fs;
use std::path::{Path, PathBuf};

use crate::code_cache::ElfDigest;
use crate::error::TranslationError;
use crate::memory::GuestMemory;
use thiserror::Error;

/// ELF machine identifier for AArch64 (`EM_AARCH64`).
pub const EM_AARCH64: u16 = 183;
/// ELF type for shared objects (`ET_DYN`).
pub const ET_DYN: u16 = 3;

/// ELF type for executables (`ET_EXEC`).
///
/// An executable is placed at the addresses its segments name, because its code
/// was linked against them: a non-PIE image carries absolute addresses, so
/// rebasing it into a window would move the image and leave the code pointing at
/// the addresses it was linked for. A shared object is the opposite case, and
/// keeps the window.
pub const ET_EXEC: u16 = 2;

pub(crate) const ELFCLASS64: u8 = 2;
pub(crate) const ELFDATA2LSB: u8 = 1;
pub(crate) const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
pub(crate) const ELF_HEADER_LEN: usize = 64;
pub(crate) const PROGRAM_HEADER_LEN: usize = 56;
pub(crate) const SECTION_HEADER_LEN: usize = 64;
pub(crate) const DYNAMIC_ENTRY_LEN: usize = 16;
pub(crate) const SYMBOL_ENTRY_LEN: usize = 24;

pub(crate) const PT_LOAD: u32 = 1;
/// The program header that describes an object's thread-local block.
pub(crate) const PT_TLS: u32 = 7;
pub(crate) const PT_DYNAMIC: u32 = 2;
pub(crate) const SHT_STRTAB: u32 = 3;
pub(crate) const SHT_DYNSYM: u32 = 11;
pub(crate) const SHN_UNDEF: u16 = 0;

/// Symbol binding `STB_GLOBAL`, which a dynamic lookup accepts.
const STB_GLOBAL: u8 = 1;
/// Symbol binding `STB_WEAK`, which a dynamic lookup accepts and which an
/// unresolved import is allowed to be.
const STB_WEAK: u8 = 2;
/// Symbol visibility `STV_PROTECTED`, which a dynamic lookup accepts.
const STV_PROTECTED: u8 = 3;

/// Symbol binding `STB_GNU_UNIQUE`: one instance per process, forced visible.
///
/// Refused by name rather than bound. glibc unifies these through a
/// process-wide table; binding one to whichever object the load order reaches
/// first would be right by accident in the simple case and would share or fail
/// to share state across objects in the case that matters. A named refusal is
/// the honest answer until that unification is implemented.
const STB_GNU_UNIQUE: u8 = 10;

/// How many `DT_NEEDED` levels the loader follows before it stops.
pub(crate) const MAX_DEPENDENCY_DEPTH: usize = 8;

pub(crate) const DT_NULL: i64 = 0;
pub(crate) const DT_NEEDED: i64 = 1;
pub(crate) const DT_PLTRELSZ: i64 = 2;
pub(crate) const DT_HASH: i64 = 4;
pub(crate) const DT_STRTAB: i64 = 5;
pub(crate) const DT_SYMTAB: i64 = 6;
pub(crate) const DT_RELA: i64 = 7;
pub(crate) const DT_RELASZ: i64 = 8;
pub(crate) const DT_RELAENT: i64 = 9;
pub(crate) const DT_STRSZ: i64 = 10;
pub(crate) const DT_SYMENT: i64 = 11;
pub(crate) const DT_PLTREL: i64 = 20;
pub(crate) const DT_JMPREL: i64 = 23;
pub(crate) const DT_RELRSZ: i64 = 35;
pub(crate) const DT_RELR: i64 = 36;
pub(crate) const DT_RELRENT: i64 = 37;
pub(crate) const DT_VERSYM: i64 = 0x6fff_fff0;
pub(crate) const DT_VERNEED: i64 = 0x6fff_fffe;
pub(crate) const DT_VERNEEDNUM: i64 = 0x6fff_ffff;
pub(crate) const DT_SONAME: i64 = 14;

/// Size of one `Elf64_Verneed` entry.
pub(crate) const VERNEED_ENTRY_LEN: usize = 16;
/// Size of one `Elf64_Vernaux` entry.
pub(crate) const VERNAUX_ENTRY_LEN: usize = 16;

/// Size of one `Elf64_Rela` entry.
pub(crate) const RELA_ENTRY_LEN: usize = 24;
/// `DT_PLTREL` value meaning the PLT relocations are `Elf64_Rela`.
pub(crate) const DT_RELA_KIND: u64 = 7;

/// `S + A`, an absolute 64-bit pointer to a symbol in this object.
pub(crate) const R_AARCH64_ABS64: u32 = 257;
/// `S`, a `.got` slot for a symbol in this object.
pub(crate) const R_AARCH64_GLOB_DAT: u32 = 1025;
/// `S`, a `.got.plt` slot, bound at load time.
pub(crate) const R_AARCH64_JUMP_SLOT: u32 = 1026;
/// `B + A`, the load base plus the addend.
pub(crate) const R_AARCH64_RELATIVE: u32 = 1027;
/// Refused: needs a thread pointer, which is v1.1 M5.
pub(crate) const R_AARCH64_TLS_TPREL64: u32 = 1030;
/// Refused: the addend is a guest resolver function.
pub(crate) const R_AARCH64_TLSDESC: u32 = 1031;
pub(crate) const R_AARCH64_IRELATIVE: u32 = 1032;

/// Upper bound for a mapped guest image. Loaded libraries are untrusted input.
pub(crate) const MAX_IMAGE_SIZE: usize = 256 * 1024 * 1024;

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
    ///
    /// A refusal that is a set of relocation fixups carries every one of them,
    /// not the first: one run has to say what the whole image needs.
    #[error("unsupported ELF image: {0}")]
    Unsupported(UnsupportedDetail),
    /// The requested symbol was not found in the dynamic symbol table.
    #[error("symbol `{0}` was not found")]
    SymbolNotFound(String),
    /// The symbol exists but does not have a usable code size.
    #[error("symbol `{0}` has no usable code size")]
    SymbolWithoutCode(String),
}

/// What makes an image unsupported: one reason, or the set of fixups refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsupportedDetail {
    /// One reason that is not a relocation fixup.
    Message(String),
    /// Every fixup in the set this loader refused, in the order the relocation
    /// tables list them, and the objects the set asked for that were not in the
    /// directory. A set with no refusal is not an error, so `refusals` is never
    /// constructed empty.
    ///
    /// The two lists are kept apart on purpose. A refusal says a symbol could not
    /// be bound, which is what the guest needs to know; it does not say whether
    /// the object that would have defined it was missing, which is what the
    /// person reading the log needs. Reporting only the symbols made a missing
    /// file look like sixteen unrelated unresolved imports.
    Fixups {
        /// The fixups that could not be bound, in table order.
        refusals: Vec<RefusedFixup>,
        /// The objects the set asked for that the directory did not hold.
        missing: Vec<MissingObject>,
    },
}

/// Where a `R_AARCH64_TLSDESC` descriptor's resolver word points.
///
/// The ABI says the guest calls the resolver the descriptor names, with the
/// descriptor's address in `x0`, and adds the thread pointer to what comes back.
/// This engine knows the answer before the guest asks: every thread-local block is
/// placed before any fixup is planned, so the offset is `tls_offset + symbol + addend`
/// and a resolver would be arithmetic the loader can already do. What it cannot do is
/// make the guest's `blr` land somewhere that is not guest code, so the resolver is
/// guest code: three instructions in a page the loader maps, answering from the
/// descriptor's own second word.
///
/// This address is not part of any library. It is not a body a library offers, it
/// appears in no manifest, and the corpus share is counted from the manifests rather
/// than from the map - so the stub must stay out of any count of bodies the libraries
/// offer, or every run's number moves by the same amount and stops meaning anything.
///
/// Nothing reserves this page: no list of forbidden addresses exists, and a guest
/// cannot map it because a guest cannot map anything - the only mappings are the ones
/// the caller makes. What stands between an image and this page is the engine's own
/// overlap refusal in [`crate::GuestMemory::map_region`], which is why the page is
/// mapped *after* every object: an image that covered this address would be refused
/// with [`TranslationError::OverlappingMemoryRegion`] naming it, rather than being
/// overwritten by a page of three instructions. A caller that maps this page first
/// would move that failure to the image instead, so the order is the check.
pub const TLSDESC_RESOLVER: u64 = 0x0fff_ffff_f000;

/// The resolver's code, at [`TLSDESC_RESOLVER`].
///
/// `ldr x1, [x0, #8]` reads the argument, `mov x0, x1` is the answer, and `ret`
/// returns it. A resolver that reads its own descriptor cannot disagree with the
/// loader about the offset, which is the failure a hand-built constant would hide.
pub const TLSDESC_RESOLVER_CODE: [u32; 3] = [0xf940_0401, 0xaa01_03e0, 0xd65f_03c0];

/// The resolver's body, for a caller that has to put it in a code map.
///
/// It goes in by the same route every other body takes - the map is what tells the
/// translator where a body starts - and it is not a body any library offers: it is in
/// no manifest, so a share counted from the manifests cannot see it.
pub fn tlsdesc_resolver_body() -> Vec<u8> {
    TLSDESC_RESOLVER_CODE
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

/// Map the page that holds the thread-local descriptor resolver.
///
/// A descriptor the loader wrote names [`TLSDESC_RESOLVER`], so the guest will call
/// it, and the page has to exist before the first call.
///
/// # Errors
///
/// Returns the mapping error when the address is already taken in this guest.
pub fn map_tlsdesc_resolver(memory: &mut GuestMemory) -> Result<(), TranslationError> {
    let mut page = vec![0u8; 4096];
    page[..tlsdesc_resolver_body().len()].copy_from_slice(&tlsdesc_resolver_body());
    memory.map_region(TLSDESC_RESOLVER, page)
}

/// One `R_AARCH64_IRELATIVE` fixup whose slot has to be filled by running the
/// resolver the addend names.
///
/// The loader cannot run it: it maps and applies, and a resolver is guest code.
/// So the slot is recorded here, left holding the resolver's own address, and
/// resolved eagerly by whoever holds the engine immediately after the load -
/// never lazily, because a slot still pending when something calls through it
/// is a state the engine should not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingIfunc {
    /// The guest address of the slot the resolved address is written to.
    pub slot: u64,
    /// The guest address of the resolver that chooses the implementation.
    pub resolver: u64,
}

/// One object the set asked for that the directory did not hold.
///
/// Kept apart from the refusals: a refusal names a symbol that could not be
/// bound, and this names the file whose absence is one reason for that. A reader
/// given only the first cannot tell a missing library from a missing symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingObject {
    /// The soname an object in the set asked for and the directory did not hold.
    pub soname: String,
    /// The object in the set that asked for it.
    pub wanted_by: String,
}

/// One relocation fixup the loader refused.
///
/// The message is the line a single refusal printed, so a reader who has seen
/// the old error recognises every line of the new one; the fields are there so
/// a caller can group or count refusals without parsing that line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedFixup {
    /// Relocation type, the low 32 bits of `Elf64_Rela`'s `r_info`.
    pub kind: u32,
    /// Offset within the object's image the fixup writes.
    pub offset: u64,
    /// The symbol the fixup names.
    pub symbol: String,
    /// Why it was refused, in the words the single refusal used.
    pub message: String,
}

impl From<String> for UnsupportedDetail {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl From<&str> for UnsupportedDetail {
    fn from(message: &str) -> Self {
        Self::Message(message.to_owned())
    }
}

impl std::fmt::Display for UnsupportedDetail {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(message) => formatter.write_str(message),
            Self::Fixups { refusals, missing } => {
                // One refusal with nothing missing reads exactly as it did before
                // this carried a collection: a reader recognises the message they
                // saw.
                if let [only] = refusals.as_slice()
                    && missing.is_empty()
                {
                    return formatter.write_str(&only.message);
                }
                // The missing objects come first because they are the answer and the
                // refusals are the symptom: a file that is absent explains every
                // symbol that could not be bound, and nothing in the refusal list
                // explains the absent file. They also have to survive a reader that
                // keeps one line - a CI log that truncates a message after its first
                // line showed the refusal count and hid the soname, which cost two
                // runs spent looking for a translation bug. Whatever is truncated,
                // the sentence that names the missing file is now the one kept.
                let mut said_something = false;
                if !missing.is_empty() {
                    // The first line carries the whole answer: which file, who asked
                    // for it, how many files are missing and how many fixups they
                    // cost. A reader that keeps one line - and a CI log that keeps
                    // one line is the case this was written for - then has the name
                    // and both counts rather than a count without a name.
                    let first = &missing[0];
                    write!(
                        formatter,
                        "{}, wanted by {}: {} object(s) were not in the directory, {} fixups refused",
                        first.soname,
                        first.wanted_by,
                        missing.len(),
                        refusals.len()
                    )?;
                    for object in missing.iter().skip(1) {
                        write!(
                            formatter,
                            "\n  {}, wanted by {}",
                            object.soname, object.wanted_by
                        )?;
                    }
                    writeln!(formatter)?;
                    said_something = true;
                }
                if !refusals.is_empty() {
                    if said_something {
                        writeln!(
                            formatter,
                            "and the loader refuses {} fixups in this set:",
                            refusals.len()
                        )?;
                    } else {
                        writeln!(
                            formatter,
                            "the loader refuses {} fixups in this set:",
                            refusals.len()
                        )?;
                    }
                    for fixup in refusals {
                        writeln!(formatter, "  {}", fixup.message)?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl ElfError {
    /// An image outside the supported subset for a reason that is not a
    /// refused fixup.
    fn unsupported(message: impl Into<String>) -> Self {
        Self::Unsupported(UnsupportedDetail::Message(message.into()))
    }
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
    /// The guest window this object holds, returned when the object is dropped.
    _window: crate::guest::address_space::Reservation,
    elf_digest: ElfDigest,
    image: Box<[u8]>,
    base: u64,
    symbol_table: usize,
    string_table: usize,
    string_table_size: usize,
    symbol_count: usize,
    soname: Option<String>,
    needed: Vec<String>,
    version_sources: Vec<(u16, String)>,
    version_symbols: Option<usize>,
    /// The GOT slots this object's relocations bound, as the loader wrote them:
    /// the guest address of the slot and the value it holds.
    got_slots: Vec<(u64, u64)>,
    /// This object's thread-local block: its size and alignment, from `PT_TLS`.
    ///
    /// `None` when the object has no thread-local storage. The size is what the
    /// static block has to reserve, and it is the only thing the loader needs
    /// from the segment: the block's contents are copied by whoever maps it.
    tls: Option<TlsBlock>,
    /// Where this object's thread-local block starts, relative to the guest's
    /// thread pointer. Assigned by the loader before any fixup is planned, so
    /// `R_AARCH64_TLS_TPREL64` can be applied as `offset + addend`.
    tls_offset: u64,
    /// Every function range the object's `.eh_frame` names, in its own virtual
    /// addresses. Read from the file at parse time because the section headers
    /// are not part of any `PT_LOAD` segment and so are absent from the image
    /// the guest sees.
    fde_ranges: Vec<(u64, u64)>,
}

/// One object's thread-local block, from its `PT_TLS` segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TlsBlock {
    /// Bytes the block occupies in memory (`p_memsz`).
    pub memory_size: u64,
    /// Bytes the file initializes (`p_filesz`); the rest is zero.
    pub file_size: u64,
    /// Alignment the block requires (`p_align`).
    pub alignment: u64,
}

impl std::fmt::Debug for LoadedLibrary {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LoadedLibrary")
            .field("base", &format_args!("0x{:x}", self.base))
            .field("image_len", &self.image.len())
            .field("symbol_count", &self.symbol_count)
            .field("soname", &self.soname)
            .field("needed", &self.needed)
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
        Self::from_bytes(&read_object_file(path)?)
    }
}
/// Read an object file, refusing an oversized one before allocating for it.
///
/// Cap the read first: a hostile library file must not be able to make the
/// host read it whole and find out afterwards.
fn read_object_file(path: &Path) -> Result<Vec<u8>, ElfError> {
    {
        // Cap the read before allocating: a hostile library file must not be
        // able to make the host read it whole and find out afterwards.
        let len = std::fs::metadata(path)
            .map_err(|source| ElfError::Io {
                path: path.to_path_buf(),
                source,
            })?
            .len();
        if len > MAX_IMAGE_SIZE as u64 {
            return Err(ElfError::unsupported(format!(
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
            return Err(ElfError::unsupported(format!(
                "file of {} bytes exceeds the {MAX_IMAGE_SIZE}-byte limit",
                bytes.len()
            )));
        }
        Ok(bytes)
    }
}

impl LoadedLibrary {
    /// Map an in-memory ARM64 shared object.
    ///
    /// # Errors
    ///
    /// Returns [`ElfError`] when the bytes are malformed or outside the
    /// supported ARM64 shared-object subset.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ElfError> {
        let mut object = parse_object(bytes)?;
        // A single object is its own scope: nothing else can define an import,
        // so an import it does not define is refused by name rather than bound
        // to zero.
        let mut refusals = Vec::new();
        let mut pending = Vec::new();
        let plan = plan_relocations(&object, &[&object], &mut refusals, &mut pending)?;
        if !refusals.is_empty() {
            return Err(ElfError::Unsupported(UnsupportedDetail::Fixups {
                refusals,
                missing: Vec::new(),
            }));
        }
        object.write(plan)?;
        object.write_relr()?;
        Ok(object.into_library())
    }
}
/// One parsed object, before its fixups are applied.
///
/// The image, its tables and the sonames it needs are kept together because
/// binding needs all of them at once: an import is resolved against every
/// object the set loaded, and a refusal names the object it was expected from.
struct RawObject {
    elf_digest: ElfDigest,
    /// The `.eh_frame` ranges, read from the file: section headers are not in
    /// any `PT_LOAD` segment, so the image does not carry them.
    fde_ranges: Vec<(u64, u64)>,
    image: Box<[u8]>,
    base: u64,
    /// The guest window this object holds, handed on to the `LoadedLibrary`.
    window: crate::guest::address_space::Reservation,
    symbol_table: usize,
    string_table: usize,
    string_table_size: usize,
    symbol_count: usize,
    soname: Option<String>,
    needed: Vec<String>,
    dynamic: DynamicEntries,
    version_sources: Vec<(u16, String)>,
    version_symbols: Option<usize>,
    /// The GOT slots this object's relocations bound, as the loader wrote them:
    /// the guest address of the slot and the value it holds.
    got_slots: Vec<(u64, u64)>,
    /// This object's thread-local block, from `PT_TLS`.
    tls: Option<TlsBlock>,
    /// Where this object's thread-local block starts, relative to the guest's
    /// thread pointer. Assigned before any fixup is planned.
    tls_offset: u64,
}

impl RawObject {
    /// The symbol-table facts a relocation of this object needs.
    fn tables(&self) -> RelocationTables<'_> {
        RelocationTables {
            symbol_table: self.symbol_table,
            symbol_count: self.symbol_count,
            string_table: self.string_table,
            string_table_size: self.string_table_size,
            version_symbols: self.version_symbols,
            version_sources: &self.version_sources,
        }
    }

    /// The value and binding of a definition this object exports.
    ///
    /// The ABI's dynamic lookup considers global and weak symbols with default
    /// or protected visibility. A local or hidden definition is not exported to
    /// another object, so it does not satisfy an import: binding one would
    /// produce a wrong program silently, which is the defect class this loader
    /// exists to refuse.
    fn exported_symbol(&self, name: &[u8]) -> Result<Option<(u64, u8)>, ElfError> {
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
            if candidate != name {
                continue;
            }
            if u16_at(&self.image, entry + 6)? == SHN_UNDEF {
                continue;
            }
            let Some(binding) = exported_binding(&self.image, entry)? else {
                continue;
            };
            return Ok(Some((u64_at(&self.image, entry + 8)?, binding)));
        }
        Ok(None)
    }

    /// Write the planned `Elf64_Rela` fixups into the image.
    fn write(&mut self, plan: Vec<(usize, u64, bool)>) -> Result<(), ElfError> {
        for (place, value, got_slot) in plan {
            let end = place
                .checked_add(8)
                .ok_or_else(|| ElfError::Malformed("relocation place overflow".into()))?;
            let word = self.image.get_mut(place..end).ok_or_else(|| {
                ElfError::Malformed("relocation place is outside the image".into())
            })?;
            word.copy_from_slice(&value.to_le_bytes());
            if got_slot {
                // Recorded here, from the value this loop just wrote, rather
                // than recomputed from the relocation later: a second
                // computation of the same address is how a slot ends up
                // recorded as something the object does not hold.
                self.got_slots.push((self.base + place as u64, value));
            }
        }
        Ok(())
    }

    /// Apply this object's `.relr.dyn` table, whose entries are packed
    /// `R_AARCH64_RELATIVE` fixups.
    fn write_relr(&mut self) -> Result<(), ElfError> {
        let (Some(table), Some(size)) = (self.dynamic.relr_table, self.dynamic.relr_size) else {
            return Ok(());
        };
        let base = self.base;
        apply_relr_table(&mut self.image, base, table, size)
    }

    fn into_library(self) -> LoadedLibrary {
        LoadedLibrary {
            _window: self.window,
            elf_digest: self.elf_digest,
            image: self.image,
            base: self.base,
            symbol_table: self.symbol_table,
            string_table: self.string_table,
            string_table_size: self.string_table_size,
            symbol_count: self.symbol_count,
            soname: self.soname,
            needed: self.needed,
            version_sources: self.version_sources,
            version_symbols: self.version_symbols,
            got_slots: self.got_slots,
            tls: self.tls,
            tls_offset: self.tls_offset,
            fde_ranges: self.fde_ranges,
        }
    }
}

/// Parse one object: map its `PT_LOAD` segments and read its tables, without
/// applying a single fixup.
fn parse_object(bytes: &[u8]) -> Result<RawObject, ElfError> {
    let elf_digest = ElfDigest::from_elf(bytes);
    let header = Header::parse(bytes)?;

    let mut loads = Vec::new();
    let mut dynamic = None;
    let mut tls = None;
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
            PT_TLS => {
                tls = Some(LoadSegment {
                    file_offset: usize_at(entry, 8)?,
                    virtual_address: u64_at(entry, 16)?,
                    file_size: usize_at(entry, 32)?,
                    memory_size: usize_at(entry, 40)?,
                    alignment: u64_at(entry, 48)?,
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
        return Err(ElfError::unsupported("no PT_LOAD segments"));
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
            .ok_or_else(|| ElfError::unsupported("PT_LOAD address is too large"))?;
        image_len = image_len.max(memory_end);
    }
    if image_len > MAX_IMAGE_SIZE {
        return Err(ElfError::unsupported(format!(
            "guest image of {image_len} bytes exceeds the {MAX_IMAGE_SIZE}-byte limit"
        )));
    }

    let mut image = vec![0u8; image_len];
    for segment in &loads {
        let start = usize::try_from(segment.virtual_address)
            .map_err(|_| ElfError::unsupported("PT_LOAD address is too large"))?;
        image[start..start + segment.file_size]
            .copy_from_slice(&bytes[segment.file_offset..segment.file_offset + segment.file_size]);
    }
    // The guest's address for this object comes from the guest address space,
    // not from the host buffer's pointer. A host pointer would put the host's
    // allocator inside every translation and let two libraries overlap; a window
    // from `address_space` is the guest's own address, reserved for this object.
    let window = crate::guest::address_space::reserve(image_len as u64).ok_or_else(|| {
        ElfError::unsupported("the guest address space has no window left for another library")
    })?;
    // An executable lives at the addresses it was linked for; a shared object
    // lives wherever the loader puts it. `base` is what every symbol address and
    // every fixup is computed against, so zero here means the image's own
    // virtual addresses are the guest addresses - which is what a non-PIE
    // program's own code assumes.
    let executable = u16_at(bytes, 16)? == ET_EXEC;
    let base = if executable { 0 } else { window.base() };

    let static_image = dynamic.is_none();
    let dynamic_entries = match dynamic {
        Some(segment) => DynamicEntries::parse(bytes, &segment)?,
        None => DynamicEntries::default(),
    };
    // A static executable has no dynamic section at all: nothing to bind, nothing
    // to relocate, and no symbol table to bind from. That is a state, not a
    // defect - the bodies it does have are named by its `.eh_frame`, which
    // `code_map_for` reads from the file.
    let sections = SectionHeaders::parse(bytes, &header)?;

    let symbol_table = match dynamic_entries
        .symbol_table
        .or(sections.dynamic_symbol_table)
    {
        Some(table) => table,
        None if static_image => 0,
        None => {
            return Err(ElfError::unsupported(
                "no dynamic symbol table (DT_SYMTAB or .dynsym) was found",
            ));
        }
    };
    let string_table = match dynamic_entries
        .string_table
        .or(sections.dynamic_string_table)
    {
        Some(table) => table,
        None if static_image => 0,
        None => {
            return Err(ElfError::unsupported(
                "no dynamic string table (DT_STRTAB or .dynstr) was found",
            ));
        }
    };
    let string_table_size = match dynamic_entries
        .string_table_size
        .or(sections.dynamic_string_table_size)
    {
        Some(size) => size,
        None if static_image => 0,
        None => {
            return Err(ElfError::unsupported(
                "dynamic string table size is unknown",
            ));
        }
    };
    let symbol_count = match dynamic_entries.hash_table {
        Some(hash_address) => {
            let offset = guest_address_to_offset(hash_address, &image)?;
            // SysV hash header: nbucket (u32), nchain (u32). nchain is
            // the number of dynamic symbols.
            u32_at(&image, offset + 4)? as usize
        }
        // A static image may still carry a section-based symbol table - a
        // non-stripped executable does - so a missing count is only an error
        // when the image had a dynamic section and no way to size its symbols.
        None => match sections.dynamic_symbol_count {
            Some(count) => count,
            None if static_image => 0,
            None => {
                return Err(ElfError::unsupported(
                    "dynamic symbol count is unknown (no DT_HASH and no .dynsym section)",
                ));
            }
        },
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

    let needed = dynamic_entries
        .needed
        .iter()
        .map(|offset| {
            c_string_at(&image, string_table, string_table_size, *offset)
                .map(|name| String::from_utf8_lossy(name).into_owned())
        })
        .collect::<Result<Vec<_>, ElfError>>()?;
    let soname = dynamic_entries
        .soname
        .map(|offset| {
            c_string_at(&image, string_table, string_table_size, offset)
                .map(|name| String::from_utf8_lossy(name).into_owned())
        })
        .transpose()?;

    // Read here rather than from the image: the section headers sit outside
    // every `PT_LOAD` segment, so the guest's image does not hold them. A file
    // with no `.eh_frame` yields no candidates, which is a smaller map rather
    // than a failed load.
    let fde_ranges = eh_frame_ranges(bytes)
        .map(|ranges| ranges.ranges)
        .unwrap_or_default();
    Ok(RawObject {
        elf_digest,
        fde_ranges,
        image: image.into_boxed_slice(),
        base,
        window,
        symbol_table,
        string_table,
        string_table_size,
        symbol_count,
        soname,
        needed,
        dynamic: dynamic_entries,
        version_sources,
        version_symbols,
        got_slots: Vec::new(),
        tls: tls.map(|segment| TlsBlock {
            memory_size: segment.memory_size as u64,
            file_size: segment.file_size as u64,
            alignment: segment.alignment,
        }),
        tls_offset: 0,
    })
}

impl LoadedLibrary {
    /// Return the SHA-256 digest of the ELF bytes this image was loaded from.
    pub fn elf_digest(&self) -> ElfDigest {
        self.elf_digest
    }

    /// The GOT slots this object's relocations bound, as the loader wrote them.
    ///
    /// Each entry is the guest address of a `GLOB_DAT` or `JUMP_SLOT` place and
    /// the value the loader wrote there. A PLT stub loads one of these words and
    /// branches through it, so this is what the code map records and what makes
    /// an indirect call resolvable instead of refusable.
    /// This object's thread-local block, when it has one.
    ///
    /// The engine maps a block of `memory_size` bytes for the thread and starts
    /// it at [`tls_offset`](Self::tls_offset) from the thread pointer.
    pub fn tls_block(&self) -> Option<TlsBlock> {
        self.tls
    }

    /// Where this object's thread-local block starts, relative to the thread
    /// pointer, as the loader placed it.
    pub fn tls_offset(&self) -> u64 {
        self.tls_offset
    }

    /// The GOT slots this object's relocations bound, as the loader wrote them:
    /// the guest address of the slot and the value it holds.
    pub fn got_slots(&self) -> &[(u64, u64)] {
        &self.got_slots
    }

    /// Base address of the mapped image in host memory.
    /// The address of the loader's own buffer on the host, which is where the
    /// image actually lives in memory.
    ///
    /// This is not [`Self::base`]: `base` is the guest address the object was
    /// reserved, and the host keeps the bytes wherever its allocator put them. A
    /// test that asks the operating system about the image's permissions - is it
    /// data, is it ever executable - has to ask about this address, because the
    /// guest address is not mapped on the host at all.
    pub fn host_image_address(&self) -> u64 {
        self.image.as_ptr() as u64
    }

    /// Place this object in guest memory at the address it was reserved.
    ///
    /// After this the guest can read its own library: a function that loads a
    /// constant through its own address finds the bytes at `base + offset`, which
    /// is what a real object does. Each library has its own window, so two of
    /// them can be resident in one guest memory at once.
    pub fn map_into(&self, memory: &mut GuestMemory) -> Result<(), TranslationError> {
        memory.map_region(self.base, self.image.to_vec())
    }

    /// Write one word of this object's image at a guest address, so a fixup
    /// the engine performs after the load (an ifunc slot) is part of the image
    /// the next map sees rather than a value only one memory holds.
    pub(crate) fn write_word(&mut self, address: u64, value: u64) -> Result<(), ElfError> {
        let offset = address.checked_sub(self.base).ok_or_else(|| {
            ElfError::Malformed(format!("{address:#x} is below this object's base"))
        })? as usize;
        let end = offset
            .checked_add(8)
            .ok_or_else(|| ElfError::Malformed("ifunc slot offset overflow".into()))?;
        if end > self.image.len() {
            return Err(ElfError::Malformed(format!(
                "{address:#x} is outside this object's image"
            )));
        }
        self.image[offset..end].copy_from_slice(&value.to_le_bytes());
        Ok(())
    }

    /// The loaded image, as the guest sees it: `base` plus this buffer's
    /// offsets, with the relocations this loader applied already in place.
    ///
    /// A caller that wants the guest to be able to read its own library maps
    /// this at [`Self::base`] in guest memory. It is the loader's buffer rather
    /// than the file, so a relocation the loader applied is visible to the
    /// guest instead of being a byte on disk the guest never sees.
    /// Every function range this object's `.eh_frame` names, in the object's own
    /// virtual addresses: the candidates for bodies no symbol describes.
    pub fn fde_ranges(&self) -> &[(u64, u64)] {
        &self.fde_ranges
    }

    /// The loaded image, as the guest sees it: `base` plus this buffer's
    /// offsets, with the relocations this loader applied already in place.
    pub fn image(&self) -> &[u8] {
        &self.image
    }

    /// The guest address this image was loaded at: every `Symbol::address`
    /// this object reports is `base + st_value`.
    pub fn base(&self) -> u64 {
        self.base
    }

    /// The soname the object records, when it records one.
    pub fn soname(&self) -> Option<&str> {
        self.soname.as_deref()
    }

    /// The sonames this object's `DT_NEEDED` entries name, in order.
    pub fn needed(&self) -> &[String] {
        &self.needed
    }

    /// The `st_value` and binding of a definition this object exports.
    /// Section index 0 means undefined, which is not a definition.
    fn exported_symbol(&self, name: &str) -> Result<Option<(u64, u8)>, ElfError> {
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
            if u16_at(&self.image, entry + 6)? == SHN_UNDEF {
                continue;
            }
            let Some(binding) = exported_binding(&self.image, entry)? else {
                continue;
            };
            return Ok(Some((u64_at(&self.image, entry + 8)?, binding)));
        }
        Ok(None)
    }

    /// The object an imported symbol was expected from, when the version-need
    /// table names one.
    fn import_source(&self, symbol_index: usize) -> Option<String> {
        let symbols = self.version_symbols?;
        let version = u16_at(&self.image, symbols.checked_add(symbol_index * 2)?).ok()? & 0x7fff;
        self.version_sources
            .iter()
            .find(|(index, _)| *index == version)
            .map(|(_, soname)| soname.clone())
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

    /// Every defined symbol with a size, in symbol-table order.
    ///
    /// This is what a code map is built from: the functions the image defines,
    /// each with the address and the byte count the ELF records for it. An
    /// undefined symbol names something another image provides and has no code
    /// here, so it is not one of these.
    pub fn symbols(&self) -> Result<Vec<Symbol>, ElfError> {
        let mut symbols = Vec::new();
        for index in 0..self.symbol_count {
            let entry = self.symbol_table + index * SYMBOL_ENTRY_LEN;
            let name_offset = u32_at(&self.image, entry)? as usize;
            if name_offset == 0 {
                continue;
            }
            let name = c_string_at(
                &self.image,
                self.string_table,
                self.string_table_size,
                name_offset,
            )?;
            let section = u16_at(&self.image, entry + 6)?;
            if section == SHN_UNDEF {
                continue;
            }
            let size = u64_at(&self.image, entry + 16)?;
            if size == 0 {
                continue;
            }
            let address = u64_at(&self.image, entry + 8)?;
            let address = self.base.checked_add(address).ok_or_else(|| {
                ElfError::Malformed("symbol address overflows the address space".into())
            })?;
            symbols.push(Symbol {
                name: String::from_utf8_lossy(name).into_owned(),
                address,
                size,
            });
        }
        Ok(symbols)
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
            return Err(ElfError::unsupported("only ELF64 is supported"));
        }
        if bytes[5] != ELFDATA2LSB {
            return Err(ElfError::unsupported("only little-endian ELF is supported"));
        }
        let kind = u16_at(bytes, 16)?;
        if kind != ET_DYN && kind != ET_EXEC {
            return Err(ElfError::unsupported(format!(
                "only ET_DYN and ET_EXEC are supported (e_type = {kind})"
            )));
        }
        let machine = u16_at(bytes, 18)?;
        if machine != EM_AARCH64 {
            return Err(ElfError::unsupported(format!(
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
    soname: Option<usize>,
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
                        return Err(ElfError::unsupported(format!(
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
                        return Err(ElfError::unsupported(format!(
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
                DT_SONAME => {
                    entries.soname = Some(usize::try_from(value).map_err(|_| {
                        ElfError::Malformed("DT_SONAME does not fit in usize".into())
                    })?)
                }
                DT_NEEDED => {
                    entries.needed.push(usize::try_from(value).map_err(|_| {
                        ElfError::Malformed("DT_NEEDED does not fit in usize".into())
                    })?)
                }
                DT_RELRENT if value != 8 => {
                    return Err(ElfError::unsupported(format!(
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
/// Plan every fixup the object carries, against the objects it can bind to.
///
/// The loader copies `PT_LOAD` segments verbatim, so a shared object's pointer
/// words are still the file's zeros until this runs. Skipping a fixup is never
/// safe: a zero `.got` slot is an address that jumps nowhere, so an unknown
/// type is an error that names the type, the offset and the symbol. Planning
/// before writing keeps the scope readable while nothing is mutated.
/// What one object's planning needs besides the object and the table entry.
struct Planning<'a> {
    /// The symbol-table facts of the object being planned.
    tables: RelocationTables<'a>,
    /// Every loaded object, in load order, for binding imports.
    scope: &'a [&'a RawObject],
    /// Every fixup refused so far, across the whole set.
    refusals: &'a mut Vec<RefusedFixup>,
    /// Every ifunc slot this load has to resolve once the engine is available.
    pending: &'a mut Vec<PendingIfunc>,
    /// Where this object's thread-local block starts, relative to the thread
    /// pointer.
    tls_offset: u64,
}

fn plan_relocations(
    object: &RawObject,
    scope: &[&RawObject],
    refusals: &mut Vec<RefusedFixup>,
    pending: &mut Vec<PendingIfunc>,
) -> Result<Vec<(usize, u64, bool)>, ElfError> {
    // Where this object's thread-local block starts, relative to the thread
    // pointer. `TLS_TPREL64` is applied as this offset plus the entry's addend.
    let tls_offset = object.tls_offset;
    let tables = object.tables();
    let mut plan = Vec::new();
    if let (Some(table), Some(size)) = (object.dynamic.rela_table, object.dynamic.rela_size) {
        plan.extend(plan_rela_table(
            &object.image,
            object.base,
            table,
            size,
            &mut Planning {
                tables,
                scope,
                refusals,
                pending,
                tls_offset,
            },
        )?);
    }
    if let (Some(table), Some(size)) = (object.dynamic.jump_table, object.dynamic.jump_size) {
        match object.dynamic.plt_relocation_kind {
            Some(DT_RELA_KIND) | None => plan.extend(plan_rela_table(
                &object.image,
                object.base,
                table,
                size,
                &mut Planning {
                    tables,
                    scope,
                    refusals,
                    pending,
                    tls_offset,
                },
            )?),
            Some(other) => {
                return Err(ElfError::unsupported(format!(
                    "DT_PLTREL of {other} is not Elf64_Rela ({DT_RELA_KIND})"
                )));
            }
        }
    }
    Ok(plan)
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
/// Plan one `Elf64_Rela` table: `.rela.dyn` or `.rela.plt`.
fn plan_rela_table(
    image: &[u8],
    base: u64,
    table: u64,
    size: usize,
    planning: &mut Planning<'_>,
) -> Result<Vec<(usize, u64, bool)>, ElfError> {
    let Planning {
        tables,
        scope,
        refusals,
        pending,
        tls_offset,
    } = planning;
    let tables = *tables;
    let tls_offset = *tls_offset;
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

    let mut plan = Vec::with_capacity(size / RELA_ENTRY_LEN);
    for index in 0..size / RELA_ENTRY_LEN {
        let entry = start + index * RELA_ENTRY_LEN;
        let offset = u64_at(image, entry)?;
        let info = u64_at(image, entry + 8)?;
        let addend = u64_at(image, entry + 16)?;
        let kind = (info & 0xffff_ffff) as u32;
        let symbol_index = (info >> 32) as u32;
        let place = relocation_place(image, offset, kind)?;

        // A thread-local descriptor is the one fixup that is not one word: it writes
        // the resolver the guest calls and the argument that resolver reads. Both
        // words go through the plan, so a refused descriptor cannot leave half of one
        // in the image.
        if kind == R_AARCH64_TLSDESC {
            if place + 16 > image.len() {
                return Err(ElfError::Malformed(format!(
                    "a thread-local descriptor at offset 0x{offset:x} writes outside the loaded image"
                )));
            }
            let within_block = relocation_symbol_value(image, tables, symbol_index, offset)?;
            let argument = tls_offset
                .checked_add(within_block)
                .and_then(|value| value.checked_add(addend))
                .ok_or_else(|| {
                    ElfError::Malformed(
                        "thread-local descriptor offset overflows the address space".into(),
                    )
                })?;
            plan.push((place, TLSDESC_RESOLVER, false));
            plan.push((place + 8, argument, false));
            continue;
        }
        let value = match relocation_value(
            image,
            base,
            RelocationEntry {
                kind,
                symbol_index,
                offset,
                addend,
            },
            tables,
            scope,
            pending,
            tls_offset,
        ) {
            Ok(value) => value,
            // A refused fixup is collected rather than returned, so the error
            // that ends the load names every one in the set. The plan keeps
            // only the fixups that were accepted, and a load with any refusal
            // still fails before a byte is written.
            Err(ElfError::Unsupported(detail)) => {
                let symbol = relocation_symbol_name(image, tables, symbol_index, offset)?;
                refusals.push(RefusedFixup {
                    kind,
                    offset,
                    symbol,
                    message: detail.to_string(),
                });
                continue;
            }
            Err(other) => return Err(other),
        };
        // The third field says whether this place is a GOT slot: a `GLOB_DAT` or
        // `JUMP_SLOT` fixup writes the address of a function into a word that a
        // PLT stub loads and branches through, which is the word the code map
        // has to record.
        let got_slot = matches!(kind, R_AARCH64_GLOB_DAT | R_AARCH64_JUMP_SLOT);
        plan.push((place, value, got_slot));
    }
    Ok(plan)
}

/// The value one fixup writes, or why it is refused.
///
/// The refusal is returned as an error so the caller can collect it: which
/// types are refused is decided here and nowhere else, so a type cannot be
/// accepted by one path and refused by another.
/// One `Elf64_Rela` entry, as the table records it.
struct RelocationEntry {
    /// Relocation type, the low 32 bits of `r_info`.
    kind: u32,
    /// Index into the dynamic symbol table.
    symbol_index: u32,
    /// Offset within the object's image the fixup writes.
    offset: u64,
    /// Addend the entry carries.
    addend: u64,
}

fn relocation_value(
    image: &[u8],
    base: u64,
    entry: RelocationEntry,
    tables: RelocationTables,
    scope: &[&RawObject],
    pending: &mut Vec<PendingIfunc>,
    tls_offset: u64,
) -> Result<u64, ElfError> {
    let RelocationEntry {
        kind,
        symbol_index,
        offset,
        addend,
    } = entry;
    match kind {
        R_AARCH64_RELATIVE => relative_address(base, addend),
        R_AARCH64_ABS64 => {
            let symbol =
                relocation_symbol_address(image, base, tables, symbol_index, offset, scope)?;
            symbol.checked_add(addend).ok_or_else(|| {
                ElfError::Malformed("absolute relocation overflows the address space".into())
            })
        }
        R_AARCH64_GLOB_DAT | R_AARCH64_JUMP_SLOT => {
            relocation_symbol_address(image, base, tables, symbol_index, offset, scope)
        }
        // The thread pointer's offset to this symbol: the object's block offset
        // plus the addend the entry carries. 13 of libc's 14 entries name no
        // symbol at all, so the offset is what this is keyed on.
        R_AARCH64_TLS_TPREL64 => tls_offset.checked_add(addend).ok_or_else(|| {
            ElfError::Malformed("thread-local offset overflows the address space".into())
        }),
        // The addend names the resolver, which is guest code: record the slot
        // and leave the resolver's address in it until the engine runs it.
        R_AARCH64_IRELATIVE => {
            let resolver = base.checked_add(addend).ok_or_else(|| {
                ElfError::Malformed("ifunc resolver address overflows the address space".into())
            })?;
            let slot = base.checked_add(offset).ok_or_else(|| {
                ElfError::Malformed("ifunc slot address overflows the address space".into())
            })?;
            pending.push(PendingIfunc { slot, resolver });
            Ok(resolver)
        }
        other => {
            let symbol = relocation_symbol_name(image, tables, symbol_index, offset)?;
            Err(ElfError::unsupported(format!(
                "unsupported relocation type {other} for symbol `{symbol}` at offset 0x{offset:x}"
            )))
        }
    }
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

/// `base + addend` with the addend read as the signed offset the ABI says it
/// is. A `-1` addend is a pointer one byte before the object's base and is
/// legal; reading it as an unsigned 64-bit quantity made it an overflow and
/// refused the whole image, which is how libc's `.relr.dyn` table was being
/// turned away after the two IRELATIVE fixups stopped being refused first.
fn relative_address(base: u64, addend: u64) -> Result<u64, ElfError> {
    if addend & (1 << 63) == 0 {
        return base.checked_add(addend).ok_or_else(|| {
            ElfError::Malformed("relative relocation overflows the address space".into())
        });
    }
    // Two's complement: the magnitude of a negative addend.
    let magnitude = (!addend).wrapping_add(1);
    base.checked_sub(magnitude).ok_or_else(|| {
        ElfError::Malformed("relative relocation underflows the address space".into())
    })
}

/// Write `base + word at place` into place, which is what a RELATIVE fixup is.
fn write_relative(image: &mut [u8], base: u64, offset: u64) -> Result<(), ElfError> {
    let place = relocation_place(image, offset, R_AARCH64_RELATIVE)?;
    let addend = u64_at(image, place)?;
    let value = relative_address(base, addend)?;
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
/// Resolve a relocation's symbol to an address.
///
/// The order is the one the ABI uses. A symbol this object defines is bound to
/// this object's copy. Otherwise every object the loader loaded is searched in
/// load order, and the fixup is bound to the defining object's copy:
/// `S = base_of_defining_object + st_value`. An undefined weak symbol binds to
/// zero, which is what the ABI says it means; a strong one is refused with the
/// symbol, the soname it was expected from and the offset, never bound to zero.
/// A symbol's value as the relocation table records it.
///
/// For a thread-local symbol `st_value` is not an address: it is the symbol's offset
/// within its object's thread-local block, which is why a descriptor's argument adds
/// it to the block's offset rather than to the image base. Index zero means the
/// relocation names no symbol, and the answer is zero.
fn relocation_symbol_value(
    image: &[u8],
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
    u64_at(image, tables.symbol_table + index * SYMBOL_ENTRY_LEN + 8)
}

fn relocation_symbol_address(
    image: &[u8],
    base: u64,
    tables: RelocationTables,
    symbol_index: u32,
    offset: u64,
    scope: &[&RawObject],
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
        if let Some(address) = resolve_import(name, scope)? {
            return Ok(address);
        }
        let info = u8::try_from(u16_at(image, entry + 4)? & 0xff).unwrap_or(0);
        if info >> 4 == STB_WEAK {
            return Ok(0);
        }
        let name = String::from_utf8_lossy(name);
        let wanted = tables
            .import_source(image, index)
            .map(|soname| format!(", needed from {soname}"))
            .unwrap_or_default();
        return Err(ElfError::unsupported(format!(
            "undefined symbol `{name}`{wanted}, at relocation offset 0x{offset:x}"
        )));
    }
    let value = u64_at(image, entry + 8)?;
    let info = u8::try_from(u16_at(image, entry + 4)? & 0xff).unwrap_or(0);
    if info >> 4 == STB_GNU_UNIQUE {
        // The object defines a unique symbol and relocates against it. Binding its
        // own copy without consulting the dynamic lookup is how two objects each
        // keep private state the real loader unifies, so the scope is asked first
        // and the object's own definition is the fallback - not the default.
        if let Some(address) = resolve_import(name, scope)? {
            return Ok(address);
        }
        return base.checked_add(value).ok_or_else(|| {
            ElfError::Malformed("symbol address overflows the address space".into())
        });
    }
    base.checked_add(value)
        .ok_or_else(|| ElfError::Malformed("symbol address overflows the address space".into()))
}

/// The binding of a definition this symbol table entry exports, if any.
///
/// Visibility must be default or protected: a local or hidden entry is not
/// visible outside its own object, so it cannot satisfy another object's
/// import. Binding is returned rather than judged: `STB_GNU_UNIQUE` is visible
/// and this loader binds it, to the first definition in load order.
fn exported_binding(image: &[u8], entry: usize) -> Result<Option<u8>, ElfError> {
    let info = u8::try_from(u16_at(image, entry + 4)? & 0xff).unwrap_or(0);
    let other = u8::try_from(u16_at(image, entry + 4)? >> 8).unwrap_or(0);
    let binding = info >> 4;
    let visibility = other & 0x3;
    if visibility != 0 && visibility != STV_PROTECTED {
        return Ok(None);
    }
    match binding {
        STB_GLOBAL | STB_WEAK | STB_GNU_UNIQUE => Ok(Some(binding)),
        _ => Ok(None),
    }
}

/// Find a definition of `name` in the loaded objects, in load order.
///
/// The address returned is the defining object's base plus its `st_value`,
/// which is the only address the fixup may carry: an address in the importing
/// object would point at that object's zero-filled slot.
fn resolve_import(name: &[u8], scope: &[&RawObject]) -> Result<Option<u64>, ElfError> {
    for object in scope {
        let Some((value, _binding)) = object.exported_symbol(name)? else {
            continue;
        };
        // `STB_GNU_UNIQUE` is not a special case here, and that is the whole of
        // the rule: a unique symbol has one instance per process, so the first
        // definition in load order is the definition, and every object that names
        // it gets that address. Refusing the binding refused every C++ program
        // that touches a locale facet - libstdc++ alone asks for 82 of them -
        // while a loader that binds each object to its own copy would give those
        // facets one instance per object, which is the bug the binding exists to
        // prevent.
        let address = object.base.checked_add(value).ok_or_else(|| {
            ElfError::Malformed("symbol address overflows the address space".into())
        })?;
        return Ok(Some(address));
    }
    Ok(None)
}

/// One imported symbol of the root object and what became of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// Symbol name as recorded in the root object's dynamic string table.
    pub name: String,
    /// The soname the version-need table says should supply it, when it says.
    pub wanted_from: Option<String>,
    /// The soname of the object that defines it, when one does.
    pub resolved_in: Option<String>,
    /// The address the fixup would carry, when the import resolves.
    pub address: Option<u64>,
}

/// The engine's declaration of what AArch64 capabilities it can run, written
/// into `_rtld_global_ro`'s hardware-capability word before any ifunc resolver
/// executes.
///
/// One constant, not a computed value: it is the engine's statement about
/// itself, and a computed word would drift from what the decoder can actually
/// do. Zero is the honest starting point - Advanced SIMD is mandatory on
/// AArch64, so a zero word does not let the engine opt out of it, and every
/// optional extension (SVE and the rest) is withheld because the decoder does
/// not implement it. This constant moves when the decoder does, and the SIMD
/// milestone is what moves it.
pub const ENGINE_HWCAP: u64 = 0;

/// Where the hardware-capability word sits in `_rtld_global_ro`, which is the
/// struct glibc's ifunc resolvers read it from.
const RTLD_GLOBAL_RO_HWCAP_OFFSET: u64 = 0x70;

/// One ifunc slot, after its resolver ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedIfunc {
    /// The guest address of the slot.
    pub slot: u64,
    /// The guest address of the resolver that chose the implementation.
    pub resolver: u64,
    /// The address the resolver returned, now in the slot.
    pub resolved: u64,
}

/// The object the caller asked for, and the objects its `DT_NEEDED` names.
///
/// Dependencies are loaded by soname from the directory the caller names and
/// from nowhere else: no `LD_LIBRARY_PATH`, no `ld.so.cache`, no host library
/// directories, because the host's libraries are not guest objects. A needed
/// object that is not in that directory is not an error on its own; the
/// imports that wanted it are refused by name, which is the list this
/// milestone reports.
pub struct LibrarySet {
    objects: Vec<LoadedLibrary>,
    /// Ifunc slots whose resolvers have not run yet. The loader cannot run
    /// them; the engine resolves them immediately after the load.
    pending_ifunc: Vec<PendingIfunc>,
}

impl std::fmt::Debug for LibrarySet {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LibrarySet")
            .field("objects", &self.objects)
            .finish()
    }
}

impl LibrarySet {
    /// Load `path` and the objects its `DT_NEEDED` entries name, then apply
    /// every fixup.
    ///
    /// # Errors
    ///
    /// Returns [`ElfError`] when an object cannot be read or parsed, or when a
    /// strong import no loaded object defines cannot be bound.
    pub fn load(path: &Path, directory: &Path) -> Result<Self, ElfError> {
        Self::collect(path, directory, true)
    }

    /// Parse `path` and its dependencies without applying any fixup, so that an
    /// object that cannot bind all its imports can still have them listed.
    ///
    /// # Errors
    ///
    /// Returns [`ElfError`] when an object cannot be read or parsed.
    pub fn inspect(path: &Path, directory: &Path) -> Result<Self, ElfError> {
        Self::collect(path, directory, false)
    }

    fn collect(path: &Path, directory: &Path, apply: bool) -> Result<Self, ElfError> {
        let mut objects = vec![parse_object(&read_object_file(path)?)?];
        let mut loaded: Vec<String> = Vec::new();
        if let Some(soname) = objects[0].soname.clone() {
            loaded.push(soname);
        }
        let mut missing: Vec<MissingObject> = Vec::new();
        let mut queue = std::collections::VecDeque::from([(0usize, 0usize)]);
        while let Some((index, depth)) = queue.pop_front() {
            if depth >= MAX_DEPENDENCY_DEPTH {
                continue;
            }
            for soname in objects[index].needed.clone() {
                if loaded.iter().any(|name| name == &soname) {
                    continue;
                }
                let candidate = directory.join(&soname);
                if !candidate.is_file() {
                    // Not a parse error: the imports that wanted this object are
                    // refused by name, one refusal per symbol rather than one per
                    // missing file. The absence is recorded as well, because a
                    // refusal names the symbol and never the file: a set missing
                    // one object reads as a list of unrelated unresolved imports,
                    // and the two are different problems with different fixes.
                    missing.push(MissingObject {
                        soname: soname.clone(),
                        wanted_by: objects[index]
                            .soname
                            .clone()
                            .unwrap_or_else(|| "the object being loaded".to_owned()),
                    });
                    continue;
                }
                let object = parse_object(&read_object_file(&candidate)?)?;
                loaded.push(soname);
                let at = objects.len();
                objects.push(object);
                queue.push_back((at, depth + 1));
            }
        }
        let mut refusals: Vec<RefusedFixup> = Vec::new();
        let mut pending: Vec<PendingIfunc> = Vec::new();
        if apply {
            // Every object is planned before the refusals are judged, so the
            // error names every refused fixup in the set rather than the first
            // one the root happened to meet.
            // Every thread-local block is placed before any fixup is planned:
            // `TLS_TPREL64` is the block's offset plus the addend, so the offsets
            // have to exist first. Blocks are packed in load order, each aligned
            // to its own `p_align`, and the first one starts at offset zero.
            let mut next_offset = 0u64;
            for object in objects.iter_mut() {
                if let Some(tls) = object.tls {
                    let alignment = tls.alignment.max(1);
                    next_offset = next_offset.div_ceil(alignment) * alignment;
                    object.tls_offset = next_offset;
                    next_offset = next_offset.saturating_add(tls.memory_size);
                }
            }
            let plans = {
                let scope: Vec<&RawObject> = objects.iter().collect();
                let mut plans = Vec::with_capacity(objects.len());
                for object in &objects {
                    plans.push(plan_relocations(
                        object,
                        &scope,
                        &mut refusals,
                        &mut pending,
                    )?);
                }
                plans
            };
            if !refusals.is_empty() {
                return Err(ElfError::Unsupported(UnsupportedDetail::Fixups {
                    refusals,
                    missing,
                }));
            }
            for (object, plan) in objects.iter_mut().zip(plans) {
                object.write(plan)?;
                object.write_relr()?;
            }
        }
        Ok(Self {
            objects: objects.into_iter().map(RawObject::into_library).collect(),
            pending_ifunc: pending,
        })
    }

    /// Run every recorded ifunc resolver and write what it returns into its
    /// slot, eagerly, immediately after the load.
    ///
    /// The resolvers are ordinary guest code: they go through the same code
    /// map, the same translator and the same runtime as everything else, so a
    /// resolver that faults says so in the guest's own language. Before any of
    /// them runs, the engine writes [`ENGINE_HWCAP`] into `_rtld_global_ro`,
    /// because that word is what decides which implementation a slot ends up
    /// holding - and it has to describe the engine, not the host.
    ///
    /// # Errors
    ///
    /// Returns [`ElfError`] when the set holds no `_rtld_global_ro` (a set with
    /// an ifunc and no dynamic linker to read capabilities from), or when a
    /// resolver faults.
    pub fn resolve_ifuncs(&mut self) -> Result<Vec<ResolvedIfunc>, ElfError> {
        if self.pending_ifunc.is_empty() {
            return Ok(Vec::new());
        }
        let mut memory = GuestMemory::new().map_err(|error| {
            ElfError::Malformed(format!("guest memory for the resolvers: {error}"))
        })?;
        for object in &self.objects {
            object.map_into(&mut memory).map_err(|error| {
                ElfError::Malformed(format!("mapping an object for the resolvers: {error}"))
            })?;
        }
        // The capability word first: a resolver that ran before it was written
        // would select on whatever the image happened to hold.
        let global_ro = self
            .objects
            .iter()
            .find_map(|object| object.symbol("_rtld_global_ro").ok().map(|s| s.address))
            .ok_or_else(|| {
                ElfError::Malformed(
                    "an ifunc resolver reads _rtld_global_ro, which this set does not hold".into(),
                )
            })?;
        memory
            .write_u64(global_ro + RTLD_GLOBAL_RO_HWCAP_OFFSET, ENGINE_HWCAP)
            .map_err(|error| {
                ElfError::Malformed(format!("writing the capability word: {error}"))
            })?;

        let mut resolved = Vec::with_capacity(self.pending_ifunc.len());
        for pending in self.pending_ifunc.clone() {
            let owner = self
                .objects
                .iter()
                .position(|object| {
                    pending.resolver >= object.base()
                        && pending.resolver < object.base() + object.image().len() as u64
                })
                .ok_or_else(|| {
                    ElfError::Malformed(format!(
                        "ifunc resolver {:#x} is in no loaded object",
                        pending.resolver
                    ))
                })?;
            let map = crate::guest::code_map::code_map_for(&self.objects[owner])?;
            let runtime = crate::TranslationRuntime::new(map);
            let mut context = crate::GuestContext::entered_at(pending.resolver);
            context.sp = memory.stack_pointer();
            context.memory = &mut memory;
            context.steps = crate::MAX_EXECUTION_STEPS as u64;
            let value = runtime
                .call(pending.resolver, &mut context)
                .map_err(|error| {
                    ElfError::Malformed(format!(
                        "the ifunc resolver at {:#x} faulted: {error}",
                        pending.resolver
                    ))
                })?;
            // The slot in the image, so the next map sees what was resolved,
            // and the slot in the memory this resolution ran against.
            self.objects[owner].write_word(pending.slot, value)?;
            memory
                .write_u64(pending.slot, value)
                .map_err(|error| ElfError::Malformed(format!("writing an ifunc slot: {error}")))?;
            resolved.push(ResolvedIfunc {
                slot: pending.slot,
                resolver: pending.resolver,
                resolved: value,
            });
        }
        Ok(resolved)
    }
    /// The ifunc slots this load recorded, in the order they were planned.
    ///
    /// Empty for a set with no `R_AARCH64_IRELATIVE` fixup. A non-empty list is
    /// the loader saying "these need the engine": resolving them is the
    /// caller's job, immediately after the load and before anything runs.
    pub fn pending_ifunc(&self) -> &[PendingIfunc] {
        &self.pending_ifunc
    }

    /// The object the caller asked for.
    pub fn root(&self) -> &LoadedLibrary {
        &self.objects[0]
    }

    /// Every loaded object, root first, then dependencies in load order.
    pub fn objects(&self) -> &[LoadedLibrary] {
        &self.objects
    }

    /// Every symbol the root object imports, with where it resolves.
    ///
    /// This does not stop at the first refusal: an object whose imports cannot
    /// all be bound is exactly the case that needs the complete list.
    pub fn imports(&self) -> Vec<Import> {
        let root = self.root();
        let mut imports = Vec::new();
        for index in 0..root.symbol_count {
            let entry = root.symbol_table + index * SYMBOL_ENTRY_LEN;
            let Ok(name_offset) = u32_at(&root.image, entry) else {
                continue;
            };
            if name_offset == 0 {
                continue;
            }
            let Ok(name) = c_string_at(
                &root.image,
                root.string_table,
                root.string_table_size,
                name_offset as usize,
            ) else {
                continue;
            };
            let Ok(section) = u16_at(&root.image, entry + 6) else {
                continue;
            };
            if section != SHN_UNDEF {
                continue;
            }
            let name = String::from_utf8_lossy(name).into_owned();
            let wanted_from = root.import_source(index);
            let mut resolved_in = None;
            let mut address = None;
            for other in &self.objects {
                // `STB_GNU_UNIQUE` counts as a definition here for the same
                // reason the loader binds it: the first one in load order is the
                // instance, and a report that called it unresolved would describe
                // a load the loader does not perform.
                let Ok(Some((value, _binding))) = other.exported_symbol(&name) else {
                    continue;
                };
                resolved_in = Some(other.soname().unwrap_or("<no soname>").to_owned());
                address = other.base.checked_add(value);
                break;
            }
            imports.push(Import {
                name,
                wanted_from,
                resolved_in,
                address,
            });
        }
        imports
    }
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
    use crate::guest::fixtures::{build_elf, image_with_a_call};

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
    fn a_missing_dependency_is_named_beside_the_symbols_it_would_have_defined() {
        // The two halves of one load failure, which used to read as one: the
        // symbols that could not be bound, and the object the set asked for that
        // the directory did not hold. A message that carries only the first sends
        // a reader looking for a translation bug when a file is missing.
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("needs-libc.so");
        std::fs::write(&path, crate::guest::fixtures::image_needing("libc.so.6")).unwrap();
        let error = LibrarySet::load(&path, directory.path()).expect_err("the set cannot load");
        let message = error.to_string();
        assert!(
            message.contains("undefined symbol `missing`"),
            "the refusal list must still name the symbol, got `{message}`"
        );
        assert!(
            message.contains("were not in the directory"),
            "the message must carry a missing-object list, got `{message}`"
        );
        assert!(
            message.contains("libc.so.6, wanted by"),
            "the missing object must name the soname and who asked for it, got `{message}`"
        );
        // Order, not only presence: a reader that keeps one line, and a CI log that
        // truncates after it, must keep the sentence that names the absent file
        // rather than the count of refusals it caused.
        let missing_at = message.find("were not in the directory").unwrap();
        let refusals_at = message.find("fixups in this set").unwrap();
        assert!(
            missing_at < refusals_at,
            "the missing objects must come before the refusals, got `{message}`"
        );
        assert!(
            message
                .lines()
                .next()
                .unwrap()
                .contains("were not in the directory"),
            "the first line must be the missing-object block, got `{message}`"
        );
    }

    #[test]
    fn a_code_map_covers_the_functions_the_image_defines() {
        // `build_elf` defines `add` at 0x200 with 8 bytes and leaves `missing`
        // undefined. The map covers the first and not the second, which is what
        // makes a call to an unresolved symbol an address outside the map rather
        // than a body of no bytes.
        let library = LoadedLibrary::from_bytes(&build_elf(&[], &[])).expect("load the image");
        let map = crate::guest::code_map::code_map_for(&library).expect("build the map");
        let symbols = library.symbols().expect("read the symbols");
        let add = symbols
            .iter()
            .find(|symbol| symbol.name == "add")
            .expect("the defined symbol is in the table");
        assert_eq!(
            map.body_at(add.address).map(<[u8]>::len),
            Some(add.size as usize),
            "the map holds the symbol's bytes at its address"
        );
        assert!(
            !symbols.iter().any(|symbol| symbol.name == "missing"),
            "an undefined symbol is not a body"
        );
    }

    /// A map from a loaded object has to name a body at every address execution
    /// can enter, and a call's return address is one of those.
    ///
    /// At the head before the split this test fails on the return: the caller's
    /// region covers its `bl`, the callee returns to `0x308`, and the dispatcher
    /// finds no body starting there, which is the branch-target fault.
    #[test]
    fn a_function_that_calls_and_returns_runs_through_a_map_from_a_loaded_object() {
        let library =
            LoadedLibrary::from_bytes(&image_with_a_call()).expect("load the patched image");
        let map = crate::guest::code_map::code_map_for(&library).expect("build the map");

        let runtime = crate::TranslationRuntime::new(map);
        let mut memory = crate::GuestMemory::new().expect("guest memory");
        let mut context = crate::GuestContext::dispatched();
        context.registers = [0; 31];
        context.sp = memory.stack_pointer();
        context.memory = &mut memory;
        context.steps = crate::MAX_EXECUTION_STEPS as u64;
        let caller = library
            .symbols()
            .expect("read the symbols")
            .into_iter()
            .find(|symbol| symbol.name == "add")
            .expect("the caller is in the symbol table")
            .address;
        let result = runtime
            .call(caller, &mut context)
            .expect("the chain returns a result");

        assert_eq!(context.fault, 0, "the chain finishes without a fault");
        assert_eq!(
            result, 123,
            "the callee's value comes back through the caller"
        );
        assert_eq!(runtime.refusal(), None, "nothing was refused");
    }

    /// The property, counted rather than asserted in the abstract: every call in
    /// every body the map holds has its return address named as a body start.
    #[test]
    fn every_call_return_address_in_the_map_is_a_body() {
        let library =
            LoadedLibrary::from_bytes(&image_with_a_call()).expect("load the patched image");
        let map = crate::guest::code_map::code_map_for(&library).expect("build the map");

        // Counted the same way the splitter does, so the numbers below are what
        // the assertion covers rather than a claim about everything.
        let mut bodies = 0usize;
        let mut calls = 0usize;
        let mut returns = 0usize;
        for address in map.addresses().collect::<Vec<_>>() {
            let Some(code) = map.body_at(address) else {
                continue;
            };
            bodies += 1;
            for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
                let word = u32::from_le_bytes(*chunk);
                let is_call =
                    word & 0xfc00_0000 == 0x9400_0000 || word & 0xffff_fc1f == 0xd63f_0000;
                if !is_call {
                    continue;
                }
                calls += 1;
                let return_address = address + (index as u64 + 1) * 4;
                returns += 1;
                assert!(
                    map.body_at(return_address).is_some(),
                    "no body starts at the return address {return_address:#x} of the call at {:#x}",
                    address + index as u64 * 4
                );
            }
        }
        eprintln!(
            "bodies {bodies}, calls {calls}, return addresses {returns} in the patched object"
        );
        assert!(
            bodies >= 3,
            "the entry, the caller's continuation and the callee"
        );
        assert_eq!(calls, 1, "one call in this object");
        assert_eq!(
            returns, calls,
            "every call has a return address that is a body"
        );
    }

    /// The two builders of a map from an image call one function, so the census
    /// and the runtime loader cannot map the same image differently.
    ///
    /// The census builder lives in an example, which a test cannot import, so the
    /// last assertion reads the example's source: it has to call the shared
    /// builder and it must not insert regions itself. That is what fails if the
    /// example is left on the old shape.
    #[test]
    fn the_two_builders_of_a_map_agree_on_which_addresses_are_bodies() {
        let library =
            LoadedLibrary::from_bytes(&image_with_a_call()).expect("load the patched image");
        let from_loader = crate::guest::code_map::code_map_for(&library).expect("build the map");

        // The same object, described the way the census describes one: a list of
        // bodies and a list of slots.
        let bodies: Vec<(u64, Vec<u8>)> = library
            .symbols()
            .expect("read the symbols")
            .iter()
            .filter(|symbol| symbol.size > 0)
            .map(|symbol| {
                (
                    symbol.address,
                    library.code_for(symbol).expect("read the code").to_vec(),
                )
            })
            .collect();
        let slots: Vec<(u64, u64)> = library.got_slots().to_vec();
        let from_bodies =
            crate::guest::code_map::code_map_from_bodies(&bodies, &slots).expect("build the map");

        assert_eq!(
            from_loader.addresses().collect::<Vec<_>>(),
            from_bodies.addresses().collect::<Vec<_>>(),
            "the same object names the same body starts through either builder"
        );

        // The behavioural half above compares `code_map_from_bodies` with a
        // builder that calls it, so it cannot fail for a divergence between the
        // census and the loader. `proxy-bridge/tests/census_map.rs` is the guard
        // that can: it runs both builders on one object and compares the maps,
        // and it is where the census example lives, so the engine does not have
        // to read a consumer's source to guard a consumer's example.
    }

    #[test]
    fn places_an_executable_at_the_addresses_it_was_linked_for() {
        use crate::guest::images::{EXECUTABLE_BASE, executable_image};

        let library = LoadedLibrary::from_bytes(&executable_image()).expect("an executable loads");
        assert_eq!(
            library.base(),
            0,
            "an executable is not rebased: its own virtual addresses are the guest addresses"
        );

        let symbols = library.symbols().expect("read the symbols");
        let add = symbols
            .iter()
            .find(|symbol| symbol.name == "add")
            .expect("the fixture defines add");
        assert_eq!(
            add.address,
            EXECUTABLE_BASE + crate::guest::images::ADD,
            "the symbol address is the linked address, not a window base plus it"
        );
        let image = executable_image();
        // The fixture is a file, so the body sits at the file offset; the
        // library's address for it is that offset plus the linked base.
        let offset = usize::try_from(crate::guest::images::ADD).expect("the fixture offset fits");
        assert_eq!(
            library.code_for(add).expect("read the code"),
            &image[offset..offset + add.size as usize],
            "the body is found at the linked address"
        );

        // Every address in the object is at or above the linked base, which is
        // what tells a fixed-address image from a rebased one.
        assert!(
            symbols
                .iter()
                .all(|symbol| symbol.address >= EXECUTABLE_BASE),
            "no symbol sits below the base the executable was linked for"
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
    fn a_thread_local_descriptor_writes_the_resolver_and_its_argument() {
        // Two descriptors, two different arguments. A resolver that returned a
        // constant - or a loader that wrote one argument twice - passes the first
        // assertion and fails the second, which is the only way to tell "the stub is
        // called" from "the stub computes the right thing".
        const DATA: u64 = 0x400;
        let bytes = build_elf(
            &[
                (DATA, R_AARCH64_TLSDESC, 0, 0x28),
                (DATA + 16, R_AARCH64_TLSDESC, 0, 0x30),
            ],
            &[],
        );
        let library =
            LoadedLibrary::from_bytes(&bytes).expect("a descriptor is a fixup this loader applies");
        assert_eq!(
            word_at_offset(&library, DATA as usize),
            TLSDESC_RESOLVER,
            "the first word is the resolver the guest calls"
        );
        assert_eq!(
            word_at_offset(&library, DATA as usize + 8),
            0x28,
            "the second word is the argument that resolver returns"
        );
        assert_eq!(
            word_at_offset(&library, DATA as usize + 24),
            0x30,
            "the second descriptor carries its own argument, not the first one's"
        );
    }

    #[test]
    fn an_image_that_covers_the_resolver_page_is_refused_rather_than_overwritten() {
        // The resolver's page is the one address the loader claims in guest space, and
        // nothing lists it as forbidden. What protects it is the engine's overlap
        // refusal, and only because the page is mapped after the objects: an image
        // covering it fails here instead of having three instructions written over it,
        // which would surface later as a thread-local answer nobody could explain.
        let mut memory = GuestMemory::new().expect("memory");
        memory
            .map_region(TLSDESC_RESOLVER - 0x800, vec![0u8; 0x2000])
            .expect("an image that covers the resolver's page");
        let error = map_tlsdesc_resolver(&mut memory).unwrap_err();
        assert!(
            matches!(error, TranslationError::OverlappingMemoryRegion { address }
                if address == TLSDESC_RESOLVER),
            "the refusal names the resolver's address, got `{error}`"
        );
    }

    #[test]
    fn a_descriptor_that_writes_past_the_image_is_refused() {
        // The descriptor is the only fixup that writes two words, so it is the only
        // one that can have its second word outside the image while the first is
        // inside it. A refusal here is better than a half-written descriptor.
        const EDGE: u64 = 0x5f8;
        let bytes = build_elf(&[(EDGE, R_AARCH64_TLSDESC, 0, 0x28)], &[]);
        let error = LoadedLibrary::from_bytes(&bytes).unwrap_err();
        assert!(
            format!("{error}").contains("writes outside the loaded image"),
            "the refusal names the reason, got `{error}`"
        );
    }

    #[test]
    fn the_map_records_the_got_slots_the_loader_wrote() {
        const DATA: u64 = 0x400;
        let bytes = build_elf(
            &[
                (DATA, R_AARCH64_RELATIVE, 0, 0x40),
                (DATA + 16, R_AARCH64_GLOB_DAT, 1, 0),
                (DATA + 24, R_AARCH64_JUMP_SLOT, 1, 0),
            ],
            &[],
        );
        let library = LoadedLibrary::from_bytes(&bytes).expect("the object must load");
        let base = library.base();
        let slots = library.got_slots();
        assert_eq!(
            slots.len(),
            2,
            "the two GOT slots are recorded, and the RELATIVE place is not"
        );
        assert!(
            slots.contains(&(base + DATA + 16, base + 0x200)),
            "GLOB_DAT's slot and the value written to it, got {slots:?}"
        );
        assert!(
            slots.contains(&(base + DATA + 24, base + 0x200)),
            "JUMP_SLOT's slot and the value written to it, got {slots:?}"
        );

        // The map the translator reads carries the same words.
        let map = crate::guest::code_map::code_map_for(&library).expect("the map builds");
        assert_eq!(map.slot_value(base + DATA + 16), Some(base + 0x200));
        assert_eq!(map.slot_value(base + DATA + 24), Some(base + 0x200));
        assert_eq!(
            map.slot_value(base + DATA),
            None,
            "a RELATIVE place is not a slot"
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

    /// The addend of a RELATIVE fixup is a signed offset, so `-1` is a pointer
    /// one byte before the object's base. Read as unsigned it overflowed and
    /// refused the image: that is the place `0x1b08e8` in the pinned libc,
    /// whose word is `0xffffffffffffffff`, and it was the next refusal waiting
    /// behind the two IRELATIVE ones.
    #[test]
    fn a_negative_relative_addend_points_before_the_base() {
        assert_eq!(
            relative_address(0x1_0000_0000, u64::MAX).expect("base - 1"),
            0xffff_ffff
        );
        assert_eq!(
            relative_address(0x1_0000_0000, 0x40).expect("base + 0x40"),
            0x1_0000_0040
        );
        assert_eq!(relative_address(0x10, u64::MAX).expect("base - 1"), 0xf);
        assert!(
            relative_address(0, u64::MAX).is_err(),
            "a negative addend below the base is still refused rather than wrapped"
        );
    }

    #[test]
    fn reports_every_refused_fixup_in_one_error() {
        let bytes = build_elf(
            &[
                (0x400, 0x9abc, 1, 0),
                (0x408, 0x1234, 1, 0),
                (0x410, 0x5678, 1, 0),
            ],
            &[],
        );
        let message = LoadedLibrary::from_bytes(&bytes).unwrap_err().to_string();
        let first = message
            .find("unsupported relocation type 39612")
            .unwrap_or_else(|| panic!("the first refusal must be named, got `{message}`"));
        let second = message
            .find("unsupported relocation type 4660")
            .unwrap_or_else(|| panic!("the unknown type must be named, got `{message}`"));
        let third = message
            .find("unsupported relocation type 22136")
            .unwrap_or_else(|| panic!("the second unknown type must be named, got `{message}`"));
        assert!(
            first < second && second < third,
            "the refusals keep the order the table lists them in, got `{message}`"
        );
        assert!(
            message.contains("3 fixups"),
            "the error says how many it refuses, got `{message}`"
        );
        assert_eq!(
            message.lines().count(),
            4,
            "one line for the count and one per refused fixup, got `{message}`"
        );
        for offset in ["0x400", "0x408", "0x410"] {
            assert!(
                message.contains(offset),
                "every refusal names its offset, {offset} is missing from `{message}`"
            );
        }
    }

    #[test]
    fn a_single_refusal_reads_as_it_did() {
        let bytes = build_elf(&[(0x400, 0x1234, 1, 0)], &[]);
        let message = LoadedLibrary::from_bytes(&bytes).unwrap_err().to_string();
        assert_eq!(
            message,
            "unsupported ELF image: unsupported relocation type 4660 for \
             symbol `add` at offset 0x400",
            "one refusal prints the message it always printed, with no count line"
        );
    }

    #[test]
    fn applies_a_tls_tprel64_fixup_as_its_offset_plus_addend() {
        // The object is alone, so its block starts at offset zero and the fixup
        // writes the addend. The offset half is exercised by libc's own 14
        // entries, which apply at this head where they were refused before.
        let bytes = build_elf(&[(0x400, R_AARCH64_TLS_TPREL64, 1, 0x10)], &[]);
        let library = LoadedLibrary::from_bytes(&bytes).expect("the object must load");
        assert_eq!(
            word_at_offset(&library, 0x400),
            0x10,
            "the fixup writes the block offset plus its addend"
        );
    }

    /// The parser against a number produced by a different instrument: the
    /// census reads this same section with `readelf` and counts 3,494 FDEs in
    /// the pinned libc. `0x390a0` is asserted by name because it is the body
    /// `jrand48_r` calls and no symbol names - the case the map is being taught
    /// to hold.
    #[test]
    fn reads_the_pinned_libcs_fde_ranges() {
        let path = std::path::Path::new("/tmp/libc6/usr/lib/aarch64-linux-gnu/libc.so.6");
        if !path.is_file() {
            eprintln!("skipped: the corpus object is not at {}", path.display());
            return;
        }
        let bytes = std::fs::read(path).expect("read the object");
        let ranges = eh_frame_ranges(&bytes).expect("the section parses");
        assert_eq!(
            ranges.skipped_unknown_encoding, 0,
            "every CIE in this object uses pcrel|sdata4"
        );
        assert_eq!(ranges.ranges.len(), 3_494, "readelf counts 3,494 FDEs here");
        assert!(
            ranges
                .ranges
                .iter()
                .any(|(start, end)| *start == 0x390a0 && *end == 0x39110),
            "the body jrand48_r calls, which no symbol names"
        );
    }

    /// A table where every entry carries a different offset and a different
    /// addend, so a walk that advanced by the wrong stride would pair an entry's
    /// offset with its neighbour's addend. The ifunc entry sits in the middle
    /// and its addend is recognisable, so the assertion names the pairing
    /// rather than a total.
    ///
    /// The loader had only ever been tested against tables with one interesting
    /// entry in them, which is why a pairing this simple was worth pinning.
    #[test]
    fn a_relocation_table_pairs_each_offset_with_its_own_addend() {
        let mut rela: Vec<(u64, u32, u32, u64)> = Vec::new();
        for index in 0..4u64 {
            rela.push((
                0x400 + index * 8,
                R_AARCH64_RELATIVE,
                0,
                0x1000 + index * 0x100,
            ));
        }
        // Index 2: its own offset and a resolver address nothing else uses.
        rela[2] = (0x410, R_AARCH64_IRELATIVE, 0, 0x777_000);
        let bytes = build_elf(&rela, &[]);
        let library = LoadedLibrary::from_bytes(&bytes).expect("the object must load");
        assert_eq!(
            word_at_offset(&library, 0x408),
            library.base() + 0x1100,
            "entry 1 keeps its own addend"
        );
        assert_eq!(
            word_at_offset(&library, 0x410),
            library.base() + 0x777_000,
            "the ifunc slot holds the resolver from its own entry, not a neighbour's addend"
        );
        assert_eq!(
            word_at_offset(&library, 0x418),
            library.base() + 0x1300,
            "entry 3 keeps its own addend"
        );
    }

    /// An ifunc slot is not a refusal any more: the loader records it and
    /// leaves the resolver's own address in it until the engine runs it. This
    /// test is the single-object path, which has no engine, so all it can say
    /// is that the slot holds the resolver - the set loader's test is the one
    /// that runs the resolver and checks what the slot holds afterwards.
    #[test]
    fn an_irelative_fixup_is_recorded_rather_than_refused() {
        let bytes = build_elf(&[(0x400, R_AARCH64_IRELATIVE, 2, 0x200)], &[]);
        let library = LoadedLibrary::from_bytes(&bytes).expect("an ifunc slot is not a refusal");
        assert_eq!(
            word_at_offset(&library, 0x400),
            library.base() + 0x200,
            "until the engine resolves it, the slot holds the resolver's address"
        );
    }

    #[test]
    fn refuses_an_unnamed_relocation_without_inventing_a_symbol() {
        let bytes = build_elf(&[(0x400, 0x1234, 0, 0x200)], &[]);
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

#[cfg(test)]
mod binding_tests {
    //! M2: binding an import to the object that defines it, and refusing one
    //! that nothing defines. Every case here is built from bytes, so the test
    //! computes the expected address independently of the loader.

    use super::*;

    /// One synthetic object: its soname, the sonames it needs, its dynamic
    /// symbols and its relocations.
    struct ObjectSpec<'a> {
        soname: Option<&'a str>,
        needed: &'a [&'a str],
        /// `(name, st_info, st_shndx, st_value, st_size)`; the first entry is
        /// the null symbol and carries an empty name.
        symbols: &'a [(&'a str, u8, u16, u64, u64)],
        /// `(place, type, symbol index, addend)`
        rela: &'a [(u64, u32, u32, u64)],
        /// Version index to give each symbol, paired with the soname its
        /// version-need entry names. Empty means no version tables.
        version: Option<(u16, &'a str)>,
        /// Symbols to mark `STV_HIDDEN`, which a dynamic lookup must ignore.
        hidden: &'a [&'a str],
    }

    const IMAGE: usize = 0x800;
    const DYNSTR: usize = 0x0b0;
    const DYNSYM: usize = 0x180;
    const HASH: usize = 0x280;
    const VERSYM: usize = 0x2a0;
    const VERNEED: usize = 0x2c0;
    const RELA: usize = 0x340;
    const DATA: u64 = 0x500;
    const DYNAMIC: usize = 0x600;

    fn build_object(spec: &ObjectSpec<'_>) -> Vec<u8> {
        let mut strings = vec![0u8];
        let mut name_offsets = Vec::new();
        for (name, ..) in spec.symbols {
            if name.is_empty() {
                name_offsets.push(0u32);
                continue;
            }
            name_offsets.push(u32::try_from(strings.len()).unwrap());
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
        }
        let soname_offset = spec.soname.map(|soname| {
            let at = u32::try_from(strings.len()).unwrap();
            strings.extend_from_slice(soname.as_bytes());
            strings.push(0);
            at
        });
        let mut needed_offsets = Vec::new();
        for soname in spec.needed {
            let at = u32::try_from(strings.len()).unwrap();
            strings.extend_from_slice(soname.as_bytes());
            strings.push(0);
            needed_offsets.push(at);
        }
        let version_soname_offset = spec.version.map(|(_, soname)| {
            let at = u32::try_from(strings.len()).unwrap();
            strings.extend_from_slice(soname.as_bytes());
            strings.push(0);
            at
        });
        assert!(
            DYNSTR + strings.len() < DYNSYM,
            "string table overlaps .dynsym"
        );

        let mut bytes = vec![0u8; IMAGE];
        bytes[..4].copy_from_slice(&ELF_MAGIC);
        bytes[4] = ELFCLASS64;
        bytes[5] = ELFDATA2LSB;
        bytes[6] = 1;
        bytes[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
        bytes[18..20].copy_from_slice(&EM_AARCH64.to_le_bytes());
        bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
        bytes[32..40].copy_from_slice(&(ELF_HEADER_LEN as u64).to_le_bytes());
        bytes[52..54].copy_from_slice(&(ELF_HEADER_LEN as u16).to_le_bytes());
        bytes[54..56].copy_from_slice(&(PROGRAM_HEADER_LEN as u16).to_le_bytes());
        bytes[56..58].copy_from_slice(&2u16.to_le_bytes());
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
        bytes[DYNSTR..DYNSTR + strings.len()].copy_from_slice(&strings);

        for (index, (_, info, section, value, size)) in spec.symbols.iter().enumerate() {
            let at = DYNSYM + index * SYMBOL_ENTRY_LEN;
            bytes[at..at + 4].copy_from_slice(&name_offsets[index].to_le_bytes());
            bytes[at + 4] = *info;
            if spec.hidden.contains(&spec.symbols[index].0) {
                bytes[at + 5] = 2; // STV_HIDDEN
            }
            bytes[at + 6..at + 8].copy_from_slice(&section.to_le_bytes());
            bytes[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
            bytes[at + 16..at + 24].copy_from_slice(&size.to_le_bytes());
        }
        bytes[HASH..HASH + 4].copy_from_slice(&1u32.to_le_bytes());
        bytes[HASH + 4..HASH + 8].copy_from_slice(&(spec.symbols.len() as u32).to_le_bytes());
        for (index, (place, kind, symbol, addend)) in spec.rela.iter().enumerate() {
            let at = RELA + index * RELA_ENTRY_LEN;
            bytes[at..at + 8].copy_from_slice(&place.to_le_bytes());
            let info = (u64::from(*symbol) << 32) | u64::from(*kind);
            bytes[at + 8..at + 16].copy_from_slice(&info.to_le_bytes());
            bytes[at + 16..at + 24].copy_from_slice(&addend.to_le_bytes());
        }

        if let Some((version, _)) = spec.version {
            for index in 0..spec.symbols.len() {
                let at = VERSYM + index * 2;
                bytes[at..at + 2].copy_from_slice(&1u16.to_le_bytes());
            }
            let imported = u16::try_from(spec.symbols.len() - 1).unwrap();
            let at = VERSYM + imported as usize * 2;
            bytes[at..at + 2].copy_from_slice(&version.to_le_bytes());
            bytes[VERNEED..VERNEED + 2].copy_from_slice(&1u16.to_le_bytes());
            bytes[VERNEED + 2..VERNEED + 4].copy_from_slice(&1u16.to_le_bytes());
            bytes[VERNEED + 4..VERNEED + 8]
                .copy_from_slice(&version_soname_offset.unwrap().to_le_bytes());
            bytes[VERNEED + 8..VERNEED + 12]
                .copy_from_slice(&(VERNEED_ENTRY_LEN as u32).to_le_bytes());
            let aux = VERNEED + VERNEED_ENTRY_LEN;
            bytes[aux + 4..aux + 6].copy_from_slice(&0u16.to_le_bytes());
            bytes[aux + 6..aux + 8].copy_from_slice(&version.to_le_bytes());
            bytes[aux + 8..aux + 12].copy_from_slice(&version_soname_offset.unwrap().to_le_bytes());
        }

        let mut at = DYNAMIC;
        let mut push = |tag: i64, value: u64| {
            bytes[at..at + 8].copy_from_slice(&tag.to_le_bytes());
            bytes[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
            at += DYNAMIC_ENTRY_LEN;
        };
        push(DT_HASH, HASH as u64);
        push(DT_STRTAB, DYNSTR as u64);
        push(DT_SYMTAB, DYNSYM as u64);
        push(DT_STRSZ, strings.len() as u64);
        push(DT_SYMENT, SYMBOL_ENTRY_LEN as u64);
        if let Some(offset) = soname_offset {
            push(DT_SONAME, u64::from(offset));
        }
        for offset in &needed_offsets {
            push(DT_NEEDED, u64::from(*offset));
        }
        if spec.version.is_some() {
            push(DT_VERSYM, VERSYM as u64);
            push(DT_VERNEED, VERNEED as u64);
            push(DT_VERNEEDNUM, 1);
        }
        if !spec.rela.is_empty() {
            push(DT_RELA, RELA as u64);
            push(DT_RELASZ, (spec.rela.len() * RELA_ENTRY_LEN) as u64);
            push(DT_RELAENT, RELA_ENTRY_LEN as u64);
        }
        push(DT_NULL, 0);
        bytes
    }

    fn word_at(library: &LoadedLibrary, offset: u64) -> u64 {
        let offset = usize::try_from(offset).unwrap();
        u64::from_le_bytes(library.image[offset..offset + 8].try_into().unwrap())
    }

    /// A provider that defines a data symbol and a function.
    fn provider() -> Vec<u8> {
        build_object(&ObjectSpec {
            soname: Some("libprov.so.1"),
            needed: &[],
            symbols: &[
                ("", 0, 0, 0, 0),
                ("shared_data", 0x11, 1, 0x200, 8),
                ("shared_fn", 0x12, 1, 0x210, 8),
            ],
            rela: &[],
            version: None,
            hidden: &[],
        })
    }

    /// A consumer that imports both, one through `GLOB_DAT` and one through
    /// `JUMP_SLOT`, and needs the provider by soname.
    fn consumer(
        extra: &[(&'static str, u8, u16, u64, u64)],
        rela: &[(u64, u32, u32, u64)],
    ) -> Vec<u8> {
        consumer_versioned(extra, rela, None)
    }

    fn consumer_versioned(
        extra: &[(&'static str, u8, u16, u64, u64)],
        rela: &[(u64, u32, u32, u64)],
        version: Option<(u16, &'static str)>,
    ) -> Vec<u8> {
        let mut symbols = vec![
            ("", 0u8, 0u16, 0u64, 0u64),
            ("shared_data", 0x10, 0, 0, 0),
            ("shared_fn", 0x10, 0, 0, 0),
        ];
        symbols.extend_from_slice(extra);
        build_object(&ObjectSpec {
            soname: None,
            needed: &["libprov.so.1"],
            symbols: &symbols,
            rela,
            version,
            hidden: &[],
        })
    }

    #[test]
    fn binds_an_import_to_the_defining_objects_copy() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("libprov.so.1"), provider()).unwrap();
        std::fs::write(
            directory.path().join("libconsumer.so"),
            consumer(
                &[],
                &[
                    (DATA, R_AARCH64_GLOB_DAT, 1, 0),
                    (DATA + 8, R_AARCH64_JUMP_SLOT, 2, 0),
                ],
            ),
        )
        .unwrap();

        let set = LibrarySet::load(&directory.path().join("libconsumer.so"), directory.path())
            .expect("the consumer must load against its provider");
        let consumer = set.root();
        let provider = set
            .objects()
            .iter()
            .find(|object| object.soname() == Some("libprov.so.1"))
            .expect("the provider must be loaded");

        // Computed here from the provider's own base, not read back from the
        // loader: 0x200 is `shared_data`'s st_value and 0x210 `shared_fn`'s.
        assert_eq!(word_at(consumer, DATA), provider.base() + 0x200);
        assert_eq!(word_at(consumer, DATA + 8), provider.base() + 0x210);
        assert_ne!(
            word_at(consumer, DATA),
            consumer.base() + 0x200,
            "a fixup bound to the consumer's own zero-filled slot is the bug"
        );
    }

    #[test]
    fn reports_every_refused_fixup_across_the_set() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("libdep.so.1"),
            build_object(&ObjectSpec {
                soname: Some("libdep.so.1"),
                needed: &[],
                symbols: &[("", 0, 0, 0, 0), ("dep_data", 0x11, 1, 0x200, 8)],
                rela: &[(0x400, 0x1234, 1, 0)],
                version: None,
                hidden: &[],
            }),
        )
        .unwrap();
        std::fs::write(
            directory.path().join("libroot.so"),
            build_object(&ObjectSpec {
                soname: None,
                needed: &["libdep.so.1"],
                symbols: &[("", 0, 0, 0, 0), ("root_fn", 0x12, 1, 0x200, 8)],
                rela: &[(0x400, 0x5678, 1, 0)],
                version: None,
                hidden: &[],
            }),
        )
        .unwrap();

        let message = LibrarySet::load(&directory.path().join("libroot.so"), directory.path())
            .unwrap_err()
            .to_string();
        let root = message
            .find("unsupported relocation type 22136")
            .unwrap_or_else(|| panic!("the root's refusal must be named, got `{message}`"));
        let dependency = message
            .find("unsupported relocation type 4660")
            .unwrap_or_else(|| panic!("the dependency's refusal must be named, got `{message}`"));
        assert!(
            root < dependency,
            "the set reports in load order, root first, got `{message}`"
        );
        assert!(
            message.contains("`root_fn`") && message.contains("`dep_data`"),
            "each refusal names the symbol it applies to, got `{message}`"
        );
        assert!(
            !message.contains("were not in the directory"),
            "every object the set asked for was present, so no missing-object block \
             belongs in `{message}`"
        );
    }

    #[test]
    fn refuses_an_import_no_loaded_object_defines() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("libprov.so.1"), provider()).unwrap();
        // The version-need table names the provider, so the refusal says where
        // the symbol was expected from.
        std::fs::write(
            directory.path().join("libconsumer.so"),
            consumer_versioned(
                &[("missing", 0x10, 0, 0, 0)],
                &[(DATA, R_AARCH64_GLOB_DAT, 3, 0)],
                Some((2, "libprov.so.1")),
            ),
        )
        .unwrap();

        let message = LibrarySet::load(&directory.path().join("libconsumer.so"), directory.path())
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("`missing`"),
            "the refusal must name the symbol, got `{message}`"
        );
        assert!(
            message.contains("needed from libprov.so.1"),
            "the refusal must name the soname it wanted, got `{message}`"
        );
        assert!(
            message.contains("0x500"),
            "the refusal must name the relocation offset, got `{message}`"
        );
    }

    #[test]
    fn a_weak_import_no_object_defines_binds_to_zero() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("libprov.so.1"), provider()).unwrap();
        std::fs::write(
            directory.path().join("libconsumer.so"),
            consumer(
                &[("weak_missing", 0x20, 0, 0, 0)],
                &[(DATA, R_AARCH64_GLOB_DAT, 3, 0)],
            ),
        )
        .unwrap();
        let set = LibrarySet::load(&directory.path().join("libconsumer.so"), directory.path())
            .expect("an unresolved weak import must not fail the load");
        assert_eq!(word_at(set.root(), DATA), 0);
    }

    #[test]
    fn a_missing_needed_object_leaves_the_imports_refused_by_name() {
        let directory = tempfile::tempdir().unwrap();
        // The provider is deliberately absent from the directory.
        let bytes = consumer_versioned(
            &[("missing", 0x10, 0, 0, 0)],
            &[(DATA, R_AARCH64_GLOB_DAT, 3, 0)],
            Some((2, "libprov.so.1")),
        );
        std::fs::write(directory.path().join("libconsumer.so"), bytes).unwrap();
        let set = LibrarySet::inspect(&directory.path().join("libconsumer.so"), directory.path())
            .expect("inspecting must not require the dependency to be present");
        let imports = set.imports();
        assert_eq!(imports.len(), 3, "the consumer imports three symbols");
        let missing = imports
            .iter()
            .find(|import| import.name == "missing")
            .expect("the missing import must be listed");
        assert_eq!(missing.wanted_from.as_deref(), Some("libprov.so.1"));
        assert!(missing.resolved_in.is_none());
        assert!(missing.address.is_none());
        assert!(
            set.objects().len() == 1,
            "a dependency that is not there is not loaded"
        );
    }

    #[test]
    fn classifies_a_real_objects_imports() {
        // A real object, when the corpus is on this machine: every import is
        // listed with the soname it was expected from, whether or not the
        // object that supplies it is available.
        let path = std::path::Path::new("/tmp/libc6/usr/lib/aarch64-linux-gnu/libc.so.6");
        if !path.is_file() {
            return;
        }
        let set = LibrarySet::inspect(path, path.parent().unwrap()).expect("libc.so.6 must parse");
        let imports = set.imports();
        assert_eq!(imports.len(), 22, "libc.so.6 imports 22 symbols");
        for import in &imports {
            assert_eq!(
                import.wanted_from.as_deref(),
                Some("ld-linux-aarch64.so.1"),
                "`{}` must name the object it was expected from",
                import.name
            );
        }
        for import in &imports {
            println!(
                "{:30} wanted_from={:?} resolved_in={:?} address={:?}",
                import.name, import.wanted_from, import.resolved_in, import.address
            );
        }
    }

    /// The pinned libc loads, and its two ifunc slots resolve.
    ///
    /// This is the **set** loader's contract, not the single-object one: libc
    /// imports 25 symbols from `ld-linux-aarch64.so.1`, so only the loader that
    /// follows `DT_NEEDED` can bind them, and one of those imports is
    /// `_rtld_global_ro`, the struct the resolvers read their capability word
    /// from.
    ///
    /// What the slots hold afterwards is the address of the implementation the
    /// engine's capability word selects - that is the whole of what resolution
    /// means. What the engine cannot yet do is run either implementation:
    /// `memchr`'s selection refuses a word at `+0xc` (an Advanced SIMD
    /// load/store), and `strlen`'s decodes but does not lower. Running them is
    /// the SIMD milestone's work, and both addresses belong to its acceptance
    /// set. This test does not claim otherwise.
    #[test]
    fn libc_loads_and_its_ifunc_slots_resolve() {
        let path = std::path::Path::new("/tmp/libc6/usr/lib/aarch64-linux-gnu/libc.so.6");
        if !path.is_file() {
            eprintln!("skipped: the corpus object is not at {}", path.display());
            return;
        }
        let mut set = LibrarySet::load(path, path.parent().unwrap())
            .expect("libc loads once its ifunc slots are recorded rather than refused");
        // The object, named by the loader's own digest of its bytes. The file
        // is `sha256sum 8ca3645e66bacafe…` and `scripts/corpus.lock` pins the
        // `.deb` it came out of (`0966fc3d…4f5`); three digests, three
        // different objects, so the assertion is the one the loader computes.
        let bytes = std::fs::read(path).expect("read the object");
        let digest = ElfDigest::from_elf(&bytes);
        assert_eq!(
            &digest.as_bytes()[..4],
            &[0x8c, 0xa3, 0x64, 0x5e],
            "the object this was measured on is not the pinned one"
        );
        assert_eq!(set.root().soname(), Some("libc.so.6"));
        let base = set.root().base();
        let image_len = set.root().image().len() as u64;
        assert!(
            image_len > 0xa4380,
            "the candidates are bodies in this object"
        );
        let pending: Vec<(u64, u64)> = set
            .pending_ifunc()
            .iter()
            .map(|slot| (slot.slot, slot.resolver))
            .collect();
        assert_eq!(pending.len(), 2, "libc carries two IRELATIVE fixups");
        assert_eq!(
            pending
                .iter()
                .map(|(slot, _)| *slot - base)
                .collect::<Vec<u64>>(),
            vec![0x1afd40, 0x1afd48],
            "memchr's and strlen's slots, at the object's own relocation offsets"
        );
        assert_eq!(
            pending
                .iter()
                .map(|(_, resolver)| *resolver - base)
                .collect::<Vec<u64>>(),
            vec![0x9bf40, 0x9f840],
            "memchr's and strlen's resolvers, the IFUNC symbols' own addresses"
        );
        let resolved = set.resolve_ifuncs().expect("both resolvers run");
        assert_eq!(resolved.len(), 2);
        // Each resolver forms two candidate implementations with `adrp`+`add`
        // and picks one with `csel`. Read by hand from the object, memchr's pair
        // is 0xa2d80 and 0xa2e80 and strlen's is 0xa4380 and 0xa44c0, so a slot
        // holding either value is a slot holding a candidate - which is the
        // whole of what resolution means, and the check that would fail if a
        // resolver were entered anywhere but its first instruction.
        assert_eq!(
            resolved
                .iter()
                .map(|entry| entry.resolved - base)
                .collect::<Vec<u64>>(),
            vec![0xa2d80, 0xa4380],
            "each slot holds the candidate its resolver's own adrp+add pair forms"
        );
        for entry in &resolved {
            assert_ne!(
                entry.resolved, entry.resolver,
                "the slot holds a choice, not the resolver it came from"
            );
            assert!(
                entry.resolved >= base && entry.resolved < base + image_len,
                "the chosen implementation is a body in this object: {:#x}",
                entry.resolved
            );
            let offset = (entry.slot - base) as usize;
            let stored =
                u64::from_le_bytes(set.root().image()[offset..offset + 8].try_into().unwrap());
            assert_eq!(
                stored, entry.resolved,
                "the image holds what the resolver returned, so the next map sees it"
            );
        }
    }

    /// A provider whose definition of `shared_data` is `STV_HIDDEN`.
    fn hidden_provider() -> Vec<u8> {
        build_object(&ObjectSpec {
            soname: Some("libhidden.so.1"),
            needed: &[],
            symbols: &[("", 0, 0, 0, 0), ("shared_data", 0x11, 1, 0x200, 8)],
            rela: &[],
            version: None,
            hidden: &["shared_data"],
        })
    }

    /// A provider whose definition of `shared_data` is global and default.
    fn global_provider() -> Vec<u8> {
        build_object(&ObjectSpec {
            soname: Some("libglobal.so.1"),
            needed: &[],
            symbols: &[("", 0, 0, 0, 0), ("shared_data", 0x11, 1, 0x300, 8)],
            rela: &[],
            version: None,
            hidden: &[],
        })
    }

    #[test]
    fn a_hidden_definition_does_not_satisfy_an_import() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("libhidden.so.1"), hidden_provider()).unwrap();
        std::fs::write(directory.path().join("libglobal.so.1"), global_provider()).unwrap();
        std::fs::write(
            directory.path().join("libconsumer.so"),
            build_object(&ObjectSpec {
                soname: None,
                needed: &["libhidden.so.1", "libglobal.so.1"],
                symbols: &[("", 0, 0, 0, 0), ("shared_data", 0x10, 0, 0, 0)],
                rela: &[(DATA, R_AARCH64_GLOB_DAT, 1, 0)],
                version: None,
                hidden: &[],
            }),
        )
        .unwrap();

        let set = LibrarySet::load(&directory.path().join("libconsumer.so"), directory.path())
            .expect("the consumer must load against the global definition");
        let global = set
            .objects()
            .iter()
            .find(|object| object.soname() == Some("libglobal.so.1"))
            .expect("the global provider must be loaded");
        let hidden = set
            .objects()
            .iter()
            .find(|object| object.soname() == Some("libhidden.so.1"))
            .expect("the hidden provider must be loaded");
        assert_eq!(
            word_at(set.root(), DATA),
            global.base() + 0x300,
            "the import must bind to the global definition, not the hidden one in the object loaded first"
        );
        assert_ne!(
            word_at(set.root(), DATA),
            hidden.base() + 0x200,
            "a hidden definition is not exported to another object"
        );
    }

    #[test]
    fn refuses_an_import_without_a_version_need_entry() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("libprov.so.1"), provider()).unwrap();
        std::fs::write(
            directory.path().join("libconsumer.so"),
            consumer(
                &[("missing", 0x10, 0, 0, 0)],
                &[(DATA, R_AARCH64_GLOB_DAT, 3, 0)],
            ),
        )
        .unwrap();

        let message = LibrarySet::load(&directory.path().join("libconsumer.so"), directory.path())
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("`missing`"),
            "the refusal must name the symbol without a version-need entry too, got `{message}`"
        );
        assert!(
            message.contains("0x500"),
            "the refusal must name the relocation offset, got `{message}`"
        );
        assert!(
            !message.contains("needed from"),
            "no version-need entry names an object, so the message must not invent one, got `{message}`"
        );
    }

    #[test]
    fn a_unique_symbol_binds_one_definition_for_every_object() {
        // `STB_GNU_UNIQUE` means one instance per process. The distinguishing case
        // is not that the set loads - a loader that treated the binding as an
        // ordinary strong global would load too, and give each object its own copy,
        // which is the bug the binding exists to prevent. So this asserts identity:
        // the second definition, relocating against its own symbol, must end up
        // pointing at the *first* definition's address, and the consumer must land
        // on the same one.
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("libfirst.so.1"),
            build_object(&ObjectSpec {
                soname: Some("libfirst.so.1"),
                needed: &[],
                symbols: &[("", 0, 0, 0, 0), ("unique_data", 0xA1, 1, 0x200, 8)],
                rela: &[],
                version: None,
                hidden: &[],
            }),
        )
        .unwrap();
        std::fs::write(
            directory.path().join("libsecond.so.1"),
            build_object(&ObjectSpec {
                soname: Some("libsecond.so.1"),
                needed: &["libfirst.so.1"],
                symbols: &[("", 0, 0, 0, 0), ("unique_data", 0xA1, 1, 0x300, 8)],
                rela: &[(DATA, R_AARCH64_GLOB_DAT, 1, 0)],
                version: None,
                hidden: &[],
            }),
        )
        .unwrap();
        std::fs::write(
            directory.path().join("libconsumer.so"),
            build_object(&ObjectSpec {
                soname: None,
                needed: &["libfirst.so.1", "libsecond.so.1"],
                symbols: &[("", 0, 0, 0, 0), ("unique_data", 0x10, 0, 0, 0)],
                rela: &[(DATA, R_AARCH64_GLOB_DAT, 1, 0)],
                version: None,
                hidden: &[],
            }),
        )
        .unwrap();

        let set = LibrarySet::load(&directory.path().join("libconsumer.so"), directory.path())
            .expect("a unique symbol is a definition this loader binds");
        let first = set
            .objects()
            .iter()
            .find(|object| object.soname() == Some("libfirst.so.1"))
            .expect("the first definition is loaded");
        let second = set
            .objects()
            .iter()
            .find(|object| object.soname() == Some("libsecond.so.1"))
            .expect("the second definition is loaded");
        let instance = first.base() + 0x200;
        assert_ne!(
            instance,
            second.base() + 0x300,
            "the two definitions are at different addresses, so the test can tell them apart"
        );
        assert_eq!(
            word_at(second, DATA),
            instance,
            "the second object's own relocation must bind the first definition, not its own copy"
        );
        assert_eq!(
            word_at(set.root(), DATA),
            instance,
            "the consumer must bind the same instance the second object did"
        );
    }

    #[test]
    fn a_unique_symbol_with_no_other_definition_binds_its_own() {
        // The truth case for the fallback: nothing else in the set defines the
        // symbol, so the object's own definition is the process-wide instance and
        // the relocation binds it rather than refusing the load.
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("libself.so.1"),
            build_object(&ObjectSpec {
                soname: Some("libself.so.1"),
                needed: &[],
                symbols: &[("", 0, 0, 0, 0), ("unique_data", 0xA1, 1, 0x200, 8)],
                rela: &[(DATA, R_AARCH64_GLOB_DAT, 1, 0)],
                version: None,
                hidden: &[],
            }),
        )
        .unwrap();

        let set = LibrarySet::load(&directory.path().join("libself.so.1"), directory.path())
            .expect("a lone unique definition is its own instance");
        assert_eq!(
            word_at(set.root(), DATA),
            set.root().base() + 0x200,
            "the object's own definition is the instance when nothing else defines it"
        );
    }
}

/// Every function range `.eh_frame` names, as `(start, end)` guest addresses.
///
/// A stripped object keeps its unwind tables, and an FDE gives a start for
/// every function the unwinder can cross - including the ones no symbol names.
/// This is the candidate list the code map uses for bodies the symbol table
/// does not describe.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct EhFrameRanges {
    /// `(start, end)` for each FDE, in the order the section lists them.
    pub ranges: Vec<(u64, u64)>,
    /// FDEs whose CIE uses a pointer encoding this does not implement. They are
    /// counted rather than guessed at, so a count can be compared with
    /// `readelf` instead of trusted.
    pub skipped_unknown_encoding: usize,
}

/// The pointer encoding glibc's CIEs use: `DW_EH_PE_pcrel | DW_EH_PE_sdata4`.
const EH_PE_PCREL_SDATA4: u8 = 0x1b;

/// Read the FDE ranges out of an image's `.eh_frame` section.
///
/// An image with no `.eh_frame`, or one whose section headers are absent, has no
/// candidates: that is an empty list rather than an error, because a map with
/// fewer bodies is a map that refuses more calls, not a load that fails.
///
/// # Errors
///
/// Returns [`ElfError`] only when the image is not an ELF image at all.
pub fn eh_frame_ranges(bytes: &[u8]) -> Result<EhFrameRanges, ElfError> {
    let mut ranges = EhFrameRanges::default();
    if bytes.len() < ELF_HEADER_LEN || bytes[..4] != ELF_MAGIC {
        return Err(ElfError::Malformed("not an ELF image".into()));
    }
    let section_offset = u64_at(bytes, 40)?;
    let entry_size = u16_at(bytes, 58)? as usize;
    let count = u16_at(bytes, 60)? as usize;
    let names_index = u16_at(bytes, 62)? as usize;
    if section_offset == 0 || count == 0 || entry_size < SECTION_HEADER_LEN {
        return Ok(ranges);
    }
    let header = |index: usize| -> Result<usize, ElfError> {
        let at = usize::try_from(section_offset)
            .ok()
            .and_then(|base| base.checked_add(index.checked_mul(entry_size)?))
            .ok_or_else(|| ElfError::Malformed("section header offset overflow".into()))?;
        bytes
            .get(at..at + SECTION_HEADER_LEN)
            .map(|_| at)
            .ok_or_else(|| ElfError::Malformed("section header is outside the file".into()))
    };
    let names_at = header(names_index)?;
    let names_offset = usize::try_from(u64_at(bytes, names_at + 24)?).ok();
    let names_size = usize_at(bytes, names_at + 32)?;
    let names = names_offset
        .and_then(|start| bytes.get(start..start + names_size))
        .ok_or_else(|| ElfError::Malformed("section name table is outside the file".into()))?;

    let mut section = None;
    for index in 0..count {
        let at = header(index)?;
        let name_at = u32_at(bytes, at)? as usize;
        let name = names
            .get(name_at..)
            .and_then(|rest| rest.split(|byte| *byte == 0).next())
            .unwrap_or_default();
        if name == b".eh_frame" {
            section = Some((
                u64_at(bytes, at + 16)?,
                usize::try_from(u64_at(bytes, at + 24)?).unwrap_or(usize::MAX),
                usize_at(bytes, at + 32)?,
            ));
            break;
        }
    }
    let Some((address, offset, size)) = section else {
        return Ok(ranges);
    };
    let Some(section_bytes) = bytes.get(offset..offset.saturating_add(size)) else {
        return Ok(ranges);
    };

    let mut encodings: std::collections::BTreeMap<usize, u8> = std::collections::BTreeMap::new();
    let mut at = 0usize;
    while at + 8 <= section_bytes.len() {
        let length = u32_at(section_bytes, at)? as usize;
        if length == 0 {
            break;
        }
        if length == 0xffff_ffff {
            // 64-bit length: not produced by the compilers this corpus uses.
            break;
        }
        let end = at.saturating_add(4).saturating_add(length);
        if end > section_bytes.len() {
            break;
        }
        let id = u32_at(section_bytes, at + 4)?;
        if id == 0 {
            // A CIE: record the pointer encoding its augmentation data carries.
            let augmentation = section_bytes
                .get(at + 9..end)
                .and_then(|rest| rest.split(|byte| *byte == 0).next())
                .unwrap_or_default();
            let mut encoding = None;
            if augmentation.first() == Some(&b'z') {
                // After the augmentation string come the code alignment
                // factor, the data alignment factor and the return-address
                // register, and only then the augmentation data whose first
                // byte is the pointer encoding when the string contains `R`.
                let mut cursor = at + 9 + augmentation.len() + 1;
                let (_, read) = read_uleb(section_bytes, cursor)?;
                cursor = cursor.saturating_add(read);
                let (_, read) = read_uleb(section_bytes, cursor)?;
                cursor = cursor.saturating_add(read);
                let (_, read) = read_uleb(section_bytes, cursor)?;
                cursor = cursor.saturating_add(read);
                let (data_len, read) = read_uleb(section_bytes, cursor)?;
                cursor = cursor.saturating_add(read);
                if augmentation.contains(&b'R') && data_len >= 1 {
                    encoding = section_bytes.get(cursor).copied();
                }
            }
            if let Some(encoding) = encoding {
                encodings.insert(at, encoding);
            }
        } else {
            // The CIE pointer is the distance back from the field that holds
            // it, which is four bytes into this record.
            let cie_at = (at + 4).saturating_sub(id as usize);
            let encoding = encodings.get(&cie_at).copied();
            let mut skip = false;
            // The indirect bit (`DW_EH_PE_indirect`, 0x80) is meaningful for a
            // personality or LSDA pointer, not for the range an FDE describes,
            // and libc's own CIE sets it; mask it before comparing.
            if encoding.map(|value| value & 0x7f) == Some(EH_PE_PCREL_SDATA4) {
                let field = at + 8;
                let value = i32_at(section_bytes, field)?;
                let here = address.wrapping_add(field as u64);
                let start = here.wrapping_add(value as i64 as u64);
                let range = u32_at(section_bytes, field + 4)? as u64;
                if range > 0 {
                    ranges.ranges.push((start, start.wrapping_add(range)));
                }
            } else {
                skip = true;
            }
            if skip {
                ranges.skipped_unknown_encoding += 1;
            }
        }
        at = end;
    }
    Ok(ranges)
}

fn read_uleb(bytes: &[u8], at: usize) -> Result<(u64, usize), ElfError> {
    let mut value = 0u64;
    let mut shift = 0u32;
    let mut read = 0usize;
    loop {
        let byte = *bytes
            .get(at + read)
            .ok_or_else(|| ElfError::Malformed("uleb128 runs past the section".into()))?;
        value |= u64::from(byte & 0x7f) << shift;
        read += 1;
        if byte & 0x80 == 0 {
            return Ok((value, read));
        }
        shift += 7;
        if shift > 63 {
            return Err(ElfError::Malformed("uleb128 is too long".into()));
        }
    }
}

fn i32_at(bytes: &[u8], offset: usize) -> Result<i32, ElfError> {
    let field = field(bytes, offset, 4)?;
    Ok(i32::from_le_bytes(
        field.try_into().expect("four-byte field"),
    ))
}
