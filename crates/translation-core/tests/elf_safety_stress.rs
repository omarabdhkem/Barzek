//! Standalone ELF-safety and cache-stress suite for `translation-core`.
//!
//! Scope: on this branch `translation-core` exposes a content-addressed
//! translation cache (`code_cache`) plus x86_64 primitives. It has no ELF
//! architecture validator; the workspace's ELF loader lives in
//! `proxy-bridge`. This suite therefore:
//!
//! - builds well-formed and malformed AArch64 ELF fixtures and classifies
//!   them with a local fixture helper that documents loader-level errors;
//! - exercises every corruption check the cache really performs, asserting
//!   descriptive errors and zero panics;
//! - stress-tests the cache from eight concurrent threads.
//!
//! It is isolated: it touches nothing in `src/` or `Cargo.toml`.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::thread;

use sha2::{Digest, Sha256};
use translation_core::code_cache::{CacheError, CodeCache, ElfDigest, MappedCode};

// ---------------------------------------------------------------------------
// 1. Minimal AArch64 ELF generator
// ---------------------------------------------------------------------------

const ELF_HEADER_LEN: usize = 64;
const PROGRAM_HEADER_LEN: usize = 56;
const SECTION_HEADER_LEN: usize = 64;

const ET_DYN: u16 = 3;
const EM_AARCH64: u16 = 0xb7;
const EM_386: u16 = 0x03;
const EM_RISCV: u16 = 0xf3;
const PT_LOAD: u32 = 1;

const TEXT_OFFSET: usize = 0x80;
const SHSTRTAB_OFFSET: usize = 0x88;
const SECTION_HEADERS_OFFSET: usize = 0xa0;
const ELF_IMAGE_LEN: usize = 0x160;

/// `add x0, x0, x1; ret`
const ADD_RET: [u8; 8] = [0x00, 0x00, 0x01, 0x8b, 0xc0, 0x03, 0x5f, 0xd6];

struct SectionSpec {
    name: u32,
    kind: u32,
    flags: u64,
    address: u64,
    size: usize,
    align: u64,
}

/// Build a structurally valid little-endian ELF64 `ET_DYN` image for
/// `EM_AARCH64` with one `PT_LOAD`, a `.text` section holding `ADD_RET`, and
/// a `.shstrtab`. `variant` is stored in `e_flags` so callers can cheaply
/// produce distinct, still-valid images.
fn aarch64_elf_variant(variant: u32) -> Vec<u8> {
    let mut image = vec![0u8; ELF_IMAGE_LEN];

    // e_ident: magic, ELFCLASS64, ELFDATA2LSB, EV_CURRENT.
    image[..4].copy_from_slice(b"\x7fELF");
    image[4] = 2;
    image[5] = 1;
    image[6] = 1;

    put_u16(&mut image, 16, ET_DYN);
    put_u16(&mut image, 18, EM_AARCH64);
    put_u32(&mut image, 20, 1);
    put_u64(&mut image, 24, TEXT_OFFSET as u64); // e_entry
    put_u64(&mut image, 32, ELF_HEADER_LEN as u64); // e_phoff
    put_u64(&mut image, 40, SECTION_HEADERS_OFFSET as u64); // e_shoff
    put_u32(&mut image, 48, variant); // e_flags
    put_u16(&mut image, 52, ELF_HEADER_LEN as u16);
    put_u16(&mut image, 54, PROGRAM_HEADER_LEN as u16);
    put_u16(&mut image, 56, 1); // e_phnum
    put_u16(&mut image, 58, SECTION_HEADER_LEN as u16);
    put_u16(&mut image, 60, 3); // e_shnum
    put_u16(&mut image, 62, 2); // e_shstrndx

    // PT_LOAD covering .text.
    let phdr = ELF_HEADER_LEN;
    put_u32(&mut image, phdr, PT_LOAD);
    put_u32(&mut image, phdr + 4, 5); // PF_R | PF_X
    put_u64(&mut image, phdr + 8, TEXT_OFFSET as u64); // p_offset
    put_u64(&mut image, phdr + 16, TEXT_OFFSET as u64); // p_vaddr
    put_u64(&mut image, phdr + 32, ADD_RET.len() as u64); // p_filesz
    put_u64(&mut image, phdr + 40, ADD_RET.len() as u64); // p_memsz
    put_u64(&mut image, phdr + 48, 0x1000); // p_align

    image[TEXT_OFFSET..TEXT_OFFSET + ADD_RET.len()].copy_from_slice(&ADD_RET);

    let shstrtab = b"\0.text\0.shstrtab\0";
    image[SHSTRTAB_OFFSET..SHSTRTAB_OFFSET + shstrtab.len()].copy_from_slice(shstrtab);

    // Section headers: index 0 is the mandatory null entry.
    write_section_header(
        &mut image,
        SECTION_HEADERS_OFFSET + SECTION_HEADER_LEN,
        SectionSpec {
            name: 1,
            kind: 1,  // SHT_PROGBITS
            flags: 6, // SHF_ALLOC | SHF_EXECINSTR
            address: TEXT_OFFSET as u64,
            size: ADD_RET.len(),
            align: 4,
        },
    );
    write_section_header(
        &mut image,
        SECTION_HEADERS_OFFSET + 2 * SECTION_HEADER_LEN,
        SectionSpec {
            name: 7,
            kind: 3, // SHT_STRTAB
            flags: 0,
            address: 0,
            size: shstrtab.len(),
            align: 1,
        },
    );

    image
}

fn aarch64_elf() -> Vec<u8> {
    aarch64_elf_variant(0)
}

fn truncated_elf(length: usize) -> Vec<u8> {
    aarch64_elf()[..length].to_vec()
}

fn wrong_architecture_elf(machine: u16) -> Vec<u8> {
    let mut image = aarch64_elf();
    put_u16(&mut image, 18, machine);
    image
}

fn elf_with_bad_magic() -> Vec<u8> {
    let mut image = aarch64_elf();
    image[1] = b'X';
    image
}

fn elf_with_bad_class() -> Vec<u8> {
    let mut image = aarch64_elf();
    image[4] = 1; // ELFCLASS32
    image
}

fn write_section_header(image: &mut [u8], base: usize, spec: SectionSpec) {
    put_u32(image, base, spec.name);
    put_u32(image, base + 4, spec.kind);
    put_u64(image, base + 8, spec.flags);
    put_u64(image, base + 16, spec.address);
    put_u64(image, base + 24, spec.address); // file offset == vaddr here
    put_u64(image, base + 32, spec.size as u64);
    put_u64(image, base + 48, spec.align);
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

// ---------------------------------------------------------------------------
// Fixture classifier (documents loader-level expectations)
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
struct ElfIdentity {
    machine: u16,
    kind: u16,
    program_headers: u16,
    section_headers: u16,
    entry: u64,
}

/// Validate the fixture the way an Android NativeBridge ELF loader would.
/// This is fixture-assertion code, not a `translation-core` API.
fn identify_elf(image: &[u8]) -> Result<ElfIdentity, String> {
    if image.len() < ELF_HEADER_LEN {
        return Err(format!(
            "truncated ELF header: {} of {ELF_HEADER_LEN} bytes",
            image.len()
        ));
    }
    if &image[..4] != b"\x7fELF" {
        return Err("invalid ELF magic".to_owned());
    }
    if image[4] != 2 {
        return Err(format!("unsupported ELF class {}", image[4]));
    }
    if image[5] != 1 {
        return Err(format!("unsupported ELF data encoding {}", image[5]));
    }

    let machine = u16_at(image, 18)?;
    if machine != EM_AARCH64 {
        return Err(format!(
            "unsupported ELF machine 0x{machine:04x}: expected AArch64 (0x{EM_AARCH64:04x})"
        ));
    }
    let kind = u16_at(image, 16)?;
    if kind != ET_DYN {
        return Err(format!("unsupported ELF type {kind}: expected ET_DYN"));
    }

    let program_offset = usize_checked(u64_at(image, 32)?)?;
    let program_entry_size = u16_at(image, 54)? as usize;
    let program_count = u16_at(image, 56)? as usize;
    let program_end = program_offset
        .checked_add(
            program_entry_size
                .checked_mul(program_count)
                .ok_or_else(|| "program header table size overflow".to_owned())?,
        )
        .ok_or_else(|| "program header table range overflow".to_owned())?;
    if program_end > image.len() {
        return Err(format!(
            "truncated program header table: needs {program_end} bytes, image has {}",
            image.len()
        ));
    }

    let section_offset = usize_checked(u64_at(image, 40)?)?;
    let section_entry_size = u16_at(image, 58)? as usize;
    let section_count = u16_at(image, 60)? as usize;
    let section_end = section_offset
        .checked_add(
            section_entry_size
                .checked_mul(section_count)
                .ok_or_else(|| "section header table size overflow".to_owned())?,
        )
        .ok_or_else(|| "section header table range overflow".to_owned())?;
    if section_end > image.len() {
        return Err(format!(
            "truncated section header table: needs {section_end} bytes, image has {}",
            image.len()
        ));
    }

    Ok(ElfIdentity {
        machine,
        kind,
        program_headers: program_count as u16,
        section_headers: section_count as u16,
        entry: u64_at(image, 24)?,
    })
}

fn u16_at(image: &[u8], offset: usize) -> Result<u16, String> {
    let bytes = field(image, offset, 2)?;
    Ok(u16::from_le_bytes(
        bytes.try_into().expect("two-byte field"),
    ))
}

fn u64_at(image: &[u8], offset: usize) -> Result<u64, String> {
    let bytes = field(image, offset, 8)?;
    Ok(u64::from_le_bytes(
        bytes.try_into().expect("eight-byte field"),
    ))
}

fn field(image: &[u8], offset: usize, length: usize) -> Result<&[u8], String> {
    let end = offset
        .checked_add(length)
        .ok_or_else(|| "field offset overflow".to_owned())?;
    image
        .get(offset..end)
        .ok_or_else(|| format!("truncated ELF field at {offset}..{end}"))
}

fn usize_checked(value: u64) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| format!("value {value} does not fit in usize"))
}

#[test]
fn elf_generator_builds_a_valid_aarch64_image() {
    let image = aarch64_elf();
    let identity = identify_elf(&image).expect("generated image must be a valid AArch64 ELF");
    assert_eq!(identity.machine, EM_AARCH64);
    assert_eq!(identity.kind, ET_DYN);
    assert_eq!(identity.program_headers, 1);
    assert_eq!(identity.section_headers, 3);
    assert_eq!(identity.entry, TEXT_OFFSET as u64);
    assert_eq!(&image[TEXT_OFFSET..TEXT_OFFSET + ADD_RET.len()], &ADD_RET);
    assert_ne!(aarch64_elf_variant(0), aarch64_elf_variant(1));
}

#[test]
fn malformed_and_wrong_architecture_images_get_descriptive_errors() {
    for length in [0, 1, 4, 16, 63] {
        let error = identify_elf(&truncated_elf(length)).unwrap_err();
        assert!(
            error.contains("truncated ELF header"),
            "length {length}: {error}"
        );
    }

    let error = identify_elf(&elf_with_bad_magic()).unwrap_err();
    assert!(error.contains("magic"), "{error}");

    let error = identify_elf(&elf_with_bad_class()).unwrap_err();
    assert!(error.contains("ELF class"), "{error}");

    for machine in [EM_386, EM_RISCV] {
        let error = identify_elf(&wrong_architecture_elf(machine)).unwrap_err();
        assert!(error.contains(&format!("0x{machine:04x}")), "{error}");
        assert!(error.contains("AArch64"), "{error}");
    }

    let mut short = aarch64_elf();
    short.truncate(ELF_HEADER_LEN + PROGRAM_HEADER_LEN - 1);
    let error = identify_elf(&short).unwrap_err();
    assert!(error.contains("truncated program header table"), "{error}");
}

// ---------------------------------------------------------------------------
// 2. Cache and digest validation
// ---------------------------------------------------------------------------

#[test]
fn elf_digests_are_deterministic_sha256_of_the_input_bytes() {
    let variants: Vec<(&str, Vec<u8>)> = vec![
        ("aarch64", aarch64_elf()),
        ("x86", wrong_architecture_elf(EM_386)),
        ("riscv", wrong_architecture_elf(EM_RISCV)),
        ("truncated", truncated_elf(63)),
        ("malformed magic", elf_with_bad_magic()),
    ];

    let mut seen = HashSet::new();
    for (label, image) in &variants {
        let digest = ElfDigest::from_elf(image);
        let expected: [u8; 32] = Sha256::digest(image).into();
        assert_eq!(digest.as_bytes(), &expected, "{label}: not SHA-256");
        assert_eq!(
            digest,
            ElfDigest::from_elf(image),
            "{label}: not deterministic"
        );
        assert!(seen.insert(*digest.as_bytes()), "{label}: digest collision");
    }
    assert_eq!(
        ElfDigest::from_elf(&variants[0].1),
        ElfDigest::from_elf(&aarch64_elf())
    );
}

#[test]
fn cache_round_trips_aarch64_elf_payloads_and_isolates_backends() {
    let directory = tempfile::tempdir().unwrap();
    let cache = CodeCache::new(directory.path(), "elf-safety-backend");
    let digest = ElfDigest::from_elf(&aarch64_elf());
    let translated: &[u8] = b"\x48\x89\xf8\xc3";

    assert!(cache.lookup(digest).unwrap().is_none());
    cache.insert(digest, translated).unwrap();

    let mapped = cache.lookup(digest).unwrap().expect("entry must exist");
    assert_eq!(mapped.as_bytes(), translated);

    // A different backend identity must not reuse the entry.
    let other = CodeCache::new(directory.path(), "other-backend");
    assert!(other.lookup(digest).unwrap().is_none());

    // Empty translated code is rejected before touching the filesystem.
    assert!(matches!(
        cache.insert(ElfDigest::from_elf(b"another elf"), b""),
        Err(CacheError::EmptyPayload)
    ));
}

type Mutation = Box<dyn Fn(&mut Vec<u8>)>;

#[test]
fn corrupted_cache_entries_are_rejected_without_panicking() {
    const CACHE_HEADER_LEN: usize = 116;

    let directory = tempfile::tempdir().unwrap();
    let cache = CodeCache::new(directory.path(), "corruption-backend");
    let digest = ElfDigest::from_elf(&aarch64_elf());
    let payload = b"translated-x86-64-code".to_vec();
    cache.insert(digest, &payload).unwrap();

    let path = single_cache_file(directory.path());
    let valid = std::fs::read(&path).unwrap();
    assert_eq!(valid.len(), CACHE_HEADER_LEN + payload.len());

    let cases: Vec<(&str, &str, Mutation)> = vec![
        (
            "truncated header",
            "header is truncated",
            Box::new(|bytes| bytes.truncate(100)),
        ),
        ("bad magic", "bad magic", Box::new(|bytes| bytes[0] ^= 0xff)),
        (
            "unsupported version",
            "unsupported format version",
            Box::new(|bytes| bytes[8..12].copy_from_slice(&99u32.to_le_bytes())),
        ),
        (
            "ELF digest mismatch",
            "ELF digest does not match the cache key",
            Box::new(|bytes| bytes[12] ^= 0x01),
        ),
        (
            "backend identity mismatch",
            "backend identity does not match",
            Box::new(|bytes| bytes[44] ^= 0x01),
        ),
        (
            "payload length mismatch",
            "payload length does not match the file",
            Box::new(|bytes| {
                let length = u64::from_le_bytes(bytes[76..84].try_into().unwrap()) + 1;
                bytes[76..84].copy_from_slice(&length.to_le_bytes());
            }),
        ),
        (
            "recorded checksum mismatch",
            "payload checksum does not match",
            Box::new(|bytes| bytes[84] ^= 0x01),
        ),
        (
            "payload corruption",
            "payload checksum does not match",
            Box::new(|bytes| bytes[CACHE_HEADER_LEN] ^= 0x01),
        ),
        (
            "empty payload",
            "payload is empty",
            Box::new(|bytes| {
                bytes[76..84].fill(0);
                bytes.truncate(CACHE_HEADER_LEN);
            }),
        ),
    ];

    for (label, expected, mutate) in cases {
        let mut corrupted = valid.clone();
        mutate(&mut corrupted);
        std::fs::write(&path, &corrupted).unwrap();

        let outcome = catch_unwind(AssertUnwindSafe(|| cache.lookup(digest)));
        let result = match outcome {
            Ok(result) => result,
            Err(_) => panic!("{label}: lookup panicked on malformed input"),
        };
        match result {
            Err(CacheError::Corrupt { reason, .. }) => assert!(
                reason.contains(expected),
                "{label}: expected `{expected}`, got `{reason}`"
            ),
            other => panic!("{label}: expected Corrupt, got {}", describe(other)),
        }
    }

    // Restoring the original bytes must make the entry valid again.
    std::fs::write(&path, &valid).unwrap();
    let mapped = cache.lookup(digest).unwrap().expect("entry must exist");
    assert_eq!(mapped.as_bytes(), payload.as_slice());
}

#[test]
fn missing_entries_return_none_instead_of_an_error() {
    let directory = tempfile::tempdir().unwrap();
    let cache = CodeCache::new(directory.path(), "empty-backend");
    assert!(
        cache
            .lookup(ElfDigest::from_elf(b"never inserted"))
            .unwrap()
            .is_none()
    );
}

fn single_cache_file(root: &Path) -> PathBuf {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(entries.len(), 1, "expected exactly one cache entry");
    entries.pop().unwrap()
}

fn describe(result: Result<Option<MappedCode>, CacheError>) -> String {
    match result {
        Ok(Some(code)) => format!("Ok(Some({} bytes))", code.as_bytes().len()),
        Ok(None) => "Ok(None)".to_owned(),
        Err(error) => format!("Err({error})"),
    }
}

// ---------------------------------------------------------------------------
// 3. Multi-threaded cache stress
// ---------------------------------------------------------------------------

type CacheEntry = (ElfDigest, Vec<u8>, Vec<u8>);

#[test]
fn eight_threads_insert_and_read_distinct_and_overlapping_entries() {
    const THREADS: usize = 8;
    const SHARED: usize = 3;
    const OWNED: usize = 6;
    const ROUNDS: usize = 20;

    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<CodeCache>();
    assert_send_sync::<ElfDigest>();

    let directory = tempfile::tempdir().unwrap();
    let cache = Arc::new(CodeCache::new(directory.path(), "stress-backend"));

    // Overlapping entries: every thread inserts and reads the same pairs.
    let shared: Arc<Vec<CacheEntry>> = Arc::new(
        (0..SHARED)
            .map(|index| {
                let elf = aarch64_elf_variant(index as u32);
                let digest = ElfDigest::from_elf(&elf);
                let payload = format!("shared-translated-code-{index}").into_bytes();
                (digest, elf, payload)
            })
            .collect(),
    );

    let barrier = Arc::new(Barrier::new(THREADS));
    let mut workers = Vec::with_capacity(THREADS);
    for thread_index in 0..THREADS {
        let cache = Arc::clone(&cache);
        let shared = Arc::clone(&shared);
        let barrier = Arc::clone(&barrier);
        workers.push(thread::spawn(move || {
            // Distinct entries: one ELF per (thread, index).
            let owned: Vec<CacheEntry> = (0..OWNED)
                .map(|index| {
                    let elf = aarch64_elf_variant((SHARED + thread_index * OWNED + index) as u32);
                    let digest = ElfDigest::from_elf(&elf);
                    let expected: [u8; 32] = Sha256::digest(&elf).into();
                    assert_eq!(
                        digest.as_bytes(),
                        &expected,
                        "thread {thread_index}: digest mismatch"
                    );
                    (
                        digest,
                        elf,
                        format!("owned-translated-code-{thread_index}-{index}").into_bytes(),
                    )
                })
                .collect();

            barrier.wait();

            for _ in 0..ROUNDS {
                for (digest, elf, payload) in shared.iter() {
                    assert_eq!(*digest, ElfDigest::from_elf(elf));
                    cache.insert(*digest, payload).unwrap();
                    let mapped = cache
                        .lookup(*digest)
                        .unwrap()
                        .expect("shared entry must exist");
                    assert_eq!(
                        mapped.as_bytes(),
                        payload.as_slice(),
                        "shared entry corrupted"
                    );
                }
                for (digest, elf, payload) in &owned {
                    assert_eq!(*digest, ElfDigest::from_elf(elf));
                    cache.insert(*digest, payload).unwrap();
                    let mapped = cache
                        .lookup(*digest)
                        .unwrap()
                        .expect("owned entry must exist");
                    assert_eq!(
                        mapped.as_bytes(),
                        payload.as_slice(),
                        "owned entry corrupted"
                    );
                }
            }
        }));
    }

    for worker in workers {
        worker.join().expect("stress worker must not panic");
    }

    // Deterministic post-condition: every key maps to its complete payload.
    for (digest, _, payload) in shared.iter() {
        let mapped = cache.lookup(*digest).unwrap().expect("entry must exist");
        assert_eq!(mapped.as_bytes(), payload.as_slice());
    }
    let entries = std::fs::read_dir(directory.path()).unwrap().count();
    assert_eq!(
        entries,
        SHARED + THREADS * OWNED,
        "exactly one cache file per unique ELF digest"
    );
}
