//! Persistent trampoline-cache tests across separate processes.

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use proxy_bridge::abi::native_bridge_itf;
use proxy_bridge::native_bridge::{code_cache_hit_count, code_cache_miss_count};
use translation_core::TRANSLATOR_CACHE_VERSION;
use translation_core::code_cache::{CodeCache, ElfDigest};

const FILE_LEN: usize = 0x800;
const TEXT_OFF: usize = 0x200;
const ADD_OFFSET: u64 = TEXT_OFF as u64;
const ADD_SIZE: u64 = 8;
const SUB_OFFSET: u64 = TEXT_OFF as u64 + 8;
const SUB_SIZE: u64 = 8;
const DYNSTR_OFF: usize = 0x300;
const DYNSYM_OFF: usize = 0x340;
const SHSTRTAB_OFF: usize = 0x500;
const SECTION_HEADERS_OFF: usize = 0x600;
const SECTION_HEADER_COUNT: usize = 5;

const CACHE_CHILD_DIR: &str = "OEM_CACHE_CHILD_DIR";
const CACHE_CHILD_FIXTURE: &str = "OEM_CACHE_CHILD_FIXTURE";
const CACHE_CHILD_HITS: &str = "OEM_CACHE_CHILD_HITS";
const CACHE_CHILD_MISSES: &str = "OEM_CACHE_CHILD_MISSES";
const SINGLE_CHILD_DIR: &str = "OEM_CACHE_SINGLE_DIR";
const SINGLE_CHILD_FIXTURE: &str = "OEM_CACHE_SINGLE_FIXTURE";
const SINGLE_CHILD_FUNCTION: &str = "OEM_CACHE_SINGLE_FUNCTION";
const SINGLE_CHILD_HITS: &str = "OEM_CACHE_SINGLE_HITS";
const SINGLE_CHILD_MISSES: &str = "OEM_CACHE_SINGLE_MISSES";
const SINGLE_CHILD_RESULT: &str = "OEM_CACHE_SINGLE_RESULT";

#[test]
fn persistent_code_cache_is_hit_in_second_process() {
    let directory = tempfile::tempdir().unwrap();
    let cache_dir = directory.path().join("cache");
    let fixture_path = directory.path().join("libcache_fixture.so");
    fs::write(&fixture_path, fixture_elf()).unwrap();

    run_child(&cache_dir, &fixture_path, 0, 3);
    assert_eq!(
        cache_entries(&cache_dir).len(),
        3,
        "each translated symbol must have its own cache entry"
    );

    run_child(&cache_dir, &fixture_path, 3, 0);

    for entry in cache_entries(&cache_dir) {
        let mut bytes = fs::read(&entry).unwrap();
        let last = bytes.last_mut().expect("cache entry has a payload");
        *last ^= 0x01;
        fs::write(&entry, bytes).unwrap();
    }
    // A checksum mismatch is rejected on lookup, so every symbol translates again.
    run_child(&cache_dir, &fixture_path, 0, 3);
}

#[test]
fn second_process_cache_hit_is_byte_identical_and_function_scoped() {
    let directory = tempfile::tempdir().unwrap();
    let cache_dir = directory.path().join("cache");
    let fixture_path = directory.path().join("libcache_fixture.so");
    fs::write(&fixture_path, fixture_elf()).unwrap();

    // First OS process translates `add` and writes its cache entry.
    let add_first = run_single_child(&cache_dir, &fixture_path, "add", 0, 1, 42);
    let add_entries = cache_entries(&cache_dir);
    assert_eq!(add_entries.len(), 1);
    let add_entry = add_entries[0].clone();
    let add_entry_bytes = fs::read(&add_entry).unwrap();

    // Second OS process asks for `add` again: it must hit the cache and report
    // the exact same translated payload bytes.
    let add_second = run_single_child(&cache_dir, &fixture_path, "add", 1, 0, 42);
    assert_eq!(
        add_first, add_second,
        "the second process must get byte-identical translated code for `add`"
    );
    assert_eq!(cache_entries(&cache_dir), vec![add_entry.clone()]);
    assert_eq!(fs::read(&add_entry).unwrap(), add_entry_bytes);

    // A separate process translates a different function from the same ELF.
    // It must miss despite the existing `add` entry, return `sub`'s code, and
    // never receive `add`'s code (the child also executes the result).
    let sub_first = run_single_child(&cache_dir, &fixture_path, "sub", 0, 1, 42);
    let sub_entries = cache_entries(&cache_dir);
    assert_eq!(sub_entries.len(), 2);
    let sub_entry = sub_entries
        .into_iter()
        .find(|path| path != &add_entry)
        .expect("sub must have its own cache entry");
    let sub_entry_bytes = fs::read(&sub_entry).unwrap();
    assert_ne!(
        add_first, sub_first,
        "`add` and `sub` must not share translated code"
    );
    assert_eq!(fs::read(&add_entry).unwrap(), add_entry_bytes);

    // A later process asking for `sub` must hit `sub`'s entry, not `add`'s,
    // with byte-identical translated code for `sub`.
    let sub_second = run_single_child(&cache_dir, &fixture_path, "sub", 1, 0, 42);
    assert_eq!(
        sub_first, sub_second,
        "the second process must get byte-identical translated code for `sub`"
    );
    let mut expected_entries = vec![add_entry.clone(), sub_entry.clone()];
    expected_entries.sort();
    let mut actual_entries = cache_entries(&cache_dir);
    actual_entries.sort();
    assert_eq!(actual_entries, expected_entries);
    assert_eq!(fs::read(&add_entry).unwrap(), add_entry_bytes);
    assert_eq!(fs::read(&sub_entry).unwrap(), sub_entry_bytes);
}

#[test]
fn trampoline_cache_single_function_child() {
    let Some(cache_dir) = std::env::var_os(SINGLE_CHILD_DIR) else {
        return;
    };
    let cache_dir = PathBuf::from(cache_dir);
    let fixture_path = PathBuf::from(std::env::var_os(SINGLE_CHILD_FIXTURE).unwrap());
    let function = std::env::var(SINGLE_CHILD_FUNCTION).unwrap();
    let expected_hits: u64 = std::env::var(SINGLE_CHILD_HITS).unwrap().parse().unwrap();
    let expected_misses: u64 = std::env::var(SINGLE_CHILD_MISSES).unwrap().parse().unwrap();
    let expected_result: u64 = std::env::var(SINGLE_CHILD_RESULT).unwrap().parse().unwrap();

    let cache_dir_c = CString::new(cache_dir.as_os_str().as_bytes()).unwrap();
    let fixture_c = CString::new(fixture_path.as_os_str().as_bytes()).unwrap();
    let instruction_set = CString::new("arm64").unwrap();
    // SAFETY: the interface is initialized at load time, and all pointers are
    // valid NUL-terminated strings that outlive the calls.
    let itf = unsafe { &*native_bridge_itf() };
    let initialize = itf.initialize.unwrap();
    assert!(unsafe {
        initialize(
            std::ptr::null(),
            cache_dir_c.as_ptr(),
            instruction_set.as_ptr(),
        )
    });

    let load_library = itf.load_library.unwrap();
    // SAFETY: `fixture_c` is a valid NUL-terminated path.
    let handle = unsafe { load_library(fixture_c.as_ptr(), 0) };
    assert!(!handle.is_null());

    let name = CString::new(function.as_str()).unwrap();
    let shorty = CString::new("JJJ").unwrap();
    let get_trampoline = itf.get_trampoline.unwrap();
    // SAFETY: the handle is live and both strings are valid NUL-terminated.
    let trampoline = unsafe { get_trampoline(handle, name.as_ptr(), shorty.as_ptr(), 3) };
    assert!(!trampoline.is_null());

    let (left, right) = match function.as_str() {
        "add" => (20u64, 22u64),
        "sub" => (50u64, 8u64),
        other => panic!("unexpected fixture function `{other}`"),
    };
    // SAFETY: the fixture functions take two u64 arguments and return guest
    // X0 in RAX.
    let call: extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(trampoline) };
    assert_eq!(
        call(left, right),
        expected_result,
        "`{function}` returned the wrong result (possibly another function's code)"
    );

    let hits = code_cache_hit_count();
    let misses = code_cache_miss_count();
    assert_eq!(hits, expected_hits);
    assert_eq!(misses, expected_misses);
    println!("CACHE_SINGLE_STATS hits={hits} misses={misses}");

    let (offset, size) = match function.as_str() {
        "add" => (ADD_OFFSET, ADD_SIZE),
        "sub" => (SUB_OFFSET, SUB_SIZE),
        other => panic!("unexpected fixture function `{other}`"),
    };
    let digest = ElfDigest::from_elf(&fs::read(&fixture_path).unwrap());
    // The entry is keyed on the entry, not the symbol: a unit is the closure of
    // bodies built from the address it was entered at, and two entries with the
    // same body set still need different bytes. The assertions below are
    // unchanged - the payload is still read back and compared byte for byte.
    let cache = CodeCache::for_unit(
        &cache_dir,
        "translator-interpreter",
        offset,
        TRANSLATOR_CACHE_VERSION,
    );
    let _ = size;
    let payload = cache
        .lookup(digest)
        .unwrap()
        .expect("requested function must have its own cache entry");
    let mut payload_hex = String::with_capacity(payload.as_bytes().len() * 2);
    for byte in payload.as_bytes() {
        use std::fmt::Write as _;
        write!(&mut payload_hex, "{byte:02x}").unwrap();
    }
    println!("CACHE_SINGLE_PAYLOAD {payload_hex}");

    let unload_library = itf.unload_library.unwrap();
    // SAFETY: the handle is owned by the bridge and unloaded exactly once.
    assert_eq!(unsafe { unload_library(handle) }, 0);
}

#[test]
fn trampoline_cache_child_process() {
    let Some(cache_dir) = std::env::var_os(CACHE_CHILD_DIR) else {
        return;
    };
    let cache_dir = PathBuf::from(cache_dir);
    let fixture_path = PathBuf::from(std::env::var_os(CACHE_CHILD_FIXTURE).unwrap());
    let expected_hits: u64 = std::env::var(CACHE_CHILD_HITS).unwrap().parse().unwrap();
    let expected_misses: u64 = std::env::var(CACHE_CHILD_MISSES).unwrap().parse().unwrap();

    let cache_dir_c = CString::new(cache_dir.as_os_str().as_bytes()).unwrap();
    let fixture_c = CString::new(fixture_path.as_os_str().as_bytes()).unwrap();
    let instruction_set = CString::new("arm64").unwrap();
    // SAFETY: the interface is initialized at load time, and all pointers are
    // valid NUL-terminated strings that outlive the calls.
    let itf = unsafe { &*native_bridge_itf() };
    let initialize = itf.initialize.unwrap();
    assert!(unsafe {
        initialize(
            std::ptr::null(),
            cache_dir_c.as_ptr(),
            instruction_set.as_ptr(),
        )
    });

    let load_library = itf.load_library.unwrap();
    // SAFETY: `fixture_c` is a valid NUL-terminated path.
    let handle = unsafe { load_library(fixture_c.as_ptr(), 0) };
    assert!(!handle.is_null());

    let get_trampoline = itf.get_trampoline.unwrap();
    let shorty = CString::new("JJJ").unwrap();

    let add_name = CString::new("add").unwrap();
    // SAFETY: the handle is live and both strings are valid NUL-terminated.
    let add_trampoline = unsafe { get_trampoline(handle, add_name.as_ptr(), shorty.as_ptr(), 3) };
    assert!(!add_trampoline.is_null());
    // SAFETY: `add` takes two u64 arguments and returns guest X0 in RAX.
    let add: extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(add_trampoline) };
    assert_eq!(add(20, 22), 42);

    let sub_name = CString::new("sub").unwrap();
    // SAFETY: the handle is live and both strings are valid NUL-terminated.
    let sub_trampoline = unsafe { get_trampoline(handle, sub_name.as_ptr(), shorty.as_ptr(), 3) };
    assert!(!sub_trampoline.is_null());
    // SAFETY: `sub` takes two u64 arguments and returns guest X0 in RAX.
    let sub: extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(sub_trampoline) };
    assert_eq!(sub(50, 8), 42);

    let mem_name = CString::new("mem").unwrap();
    // SAFETY: the handle is live and both strings are valid NUL-terminated.
    let mem_trampoline = unsafe { get_trampoline(handle, mem_name.as_ptr(), shorty.as_ptr(), 3) };
    assert!(
        !mem_trampoline.is_null(),
        "getTrampoline(mem) failed: {}",
        unsafe { std::ffi::CStr::from_ptr((itf.get_error.unwrap())()) }.to_string_lossy()
    );
    // SAFETY: `mem` stores its second argument at the guest stack address in
    // its first argument and loads it back.
    let mem: extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(mem_trampoline) };
    assert_eq!(
        mem(0x7fff_0000_0000 - 8, 0x0123_4567_89ab_cdef),
        0x0123_4567_89ab_cdef
    );

    let hits = code_cache_hit_count();
    let misses = code_cache_miss_count();
    assert_eq!(hits, expected_hits);
    assert_eq!(misses, expected_misses);
    println!("CACHE_STATS hits={hits} misses={misses}");

    let unload_library = itf.unload_library.unwrap();
    // SAFETY: the handle is owned by the bridge and unloaded exactly once.
    assert_eq!(unsafe { unload_library(handle) }, 0);
}

fn run_child(cache_dir: &Path, fixture: &Path, hits: u64, misses: u64) {
    let executable = std::env::current_exe().unwrap();
    let output = Command::new(executable)
        .arg("--exact")
        .arg("trampoline_cache_child_process")
        .arg("--nocapture")
        .env(CACHE_CHILD_DIR, cache_dir)
        .env(CACHE_CHILD_FIXTURE, fixture)
        .env(CACHE_CHILD_HITS, hits.to_string())
        .env(CACHE_CHILD_MISSES, misses.to_string())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "child process failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("CACHE_STATS hits={hits} misses={misses}")),
        "unexpected child output:\n{stdout}"
    );
}

fn run_single_child(
    cache_dir: &Path,
    fixture: &Path,
    function: &str,
    hits: u64,
    misses: u64,
    expected_result: u64,
) -> Vec<u8> {
    let executable = std::env::current_exe().unwrap();
    let output = Command::new(executable)
        .arg("--exact")
        .arg("trampoline_cache_single_function_child")
        .arg("--nocapture")
        .env(SINGLE_CHILD_DIR, cache_dir)
        .env(SINGLE_CHILD_FIXTURE, fixture)
        .env(SINGLE_CHILD_FUNCTION, function)
        .env(SINGLE_CHILD_HITS, hits.to_string())
        .env(SINGLE_CHILD_MISSES, misses.to_string())
        .env(SINGLE_CHILD_RESULT, expected_result.to_string())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "child process failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stats = format!("CACHE_SINGLE_STATS hits={hits} misses={misses}");
    assert!(
        stdout.contains(&stats),
        "unexpected child output:\n{stdout}"
    );
    let payload_hex = stdout
        .lines()
        .find_map(|line| line.strip_prefix("CACHE_SINGLE_PAYLOAD "))
        .unwrap_or_else(|| panic!("child did not report a cached payload:\n{stdout}"));
    decode_hex(payload_hex)
}

fn decode_hex(text: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0, "hex payload must have an even length");
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn cache_entries(cache_dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(cache_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "cache")
        })
        .collect()
}

fn fixture_elf() -> Vec<u8> {
    let mut image = vec![0u8; FILE_LEN];
    image[..4].copy_from_slice(b"\x7fELF");
    image[4] = 2; // ELFCLASS64
    image[5] = 1; // ELFDATA2LSB
    image[6] = 1; // EV_CURRENT
    put_u16(&mut image, 16, 3); // ET_DYN
    put_u16(&mut image, 18, 183); // EM_AARCH64
    put_u32(&mut image, 20, 1);
    put_u64(&mut image, 24, TEXT_OFF as u64);
    put_u64(&mut image, 32, 64);
    put_u64(&mut image, 40, SECTION_HEADERS_OFF as u64);
    put_u16(&mut image, 52, 64);
    put_u16(&mut image, 54, 56);
    put_u16(&mut image, 56, 1);
    put_u16(&mut image, 58, 64);
    put_u16(&mut image, 60, SECTION_HEADER_COUNT as u16);
    put_u16(&mut image, 62, 4);

    let program = 64;
    put_u32(&mut image, program, 1); // PT_LOAD
    put_u32(&mut image, program + 4, 5); // PF_R | PF_X
    put_u64(&mut image, program + 8, 0);
    put_u64(&mut image, program + 16, 0);
    put_u64(&mut image, program + 32, FILE_LEN as u64);
    put_u64(&mut image, program + 40, FILE_LEN as u64);
    put_u64(&mut image, program + 48, 0x1000);

    // add x0, x0, x1; ret; sub x0, x0, x1; ret;
    // str x1, [x0]; ldr x0, [x0]; ret
    put_u32(&mut image, TEXT_OFF, 0x8b01_0000);
    put_u32(&mut image, TEXT_OFF + 4, 0xd65f_03c0);
    put_u32(&mut image, TEXT_OFF + 8, 0xcb01_0000);
    put_u32(&mut image, TEXT_OFF + 12, 0xd65f_03c0);
    put_u32(&mut image, TEXT_OFF + 16, 0xf900_0001);
    put_u32(&mut image, TEXT_OFF + 20, 0xf940_0000);
    put_u32(&mut image, TEXT_OFF + 24, 0xd65f_03c0);

    let strings = b"\0add\0sub\0mem\0";
    image[DYNSTR_OFF..DYNSTR_OFF + strings.len()].copy_from_slice(strings);

    let dynsym = [
        (0u32, 0u64, 0u64),
        (1, TEXT_OFF as u64, 8),
        (5, (TEXT_OFF + 8) as u64, 8),
        (9, (TEXT_OFF + 16) as u64, 12),
    ];
    for (index, (name, value, size)) in dynsym.into_iter().enumerate() {
        let base = DYNSYM_OFF + index * 24;
        put_u32(&mut image, base, name);
        if name != 0 {
            image[base + 4] = 0x12; // STB_GLOBAL | STT_FUNC
        }
        put_u16(&mut image, base + 6, 1);
        put_u64(&mut image, base + 8, value);
        put_u64(&mut image, base + 16, size);
    }

    let section_names = b"\0.text\0.dynsym\0.dynstr\0.shstrtab\0";
    image[SHSTRTAB_OFF..SHSTRTAB_OFF + section_names.len()].copy_from_slice(section_names);

    write_section(
        &mut image, 1, 1, // .text
        1, 6, TEXT_OFF, 28, 0, 4, 0,
    );
    write_section(
        &mut image, 2, 7, // .dynsym
        11, 2, DYNSYM_OFF, 96, 3, 8, 24,
    );
    write_section(
        &mut image,
        3,
        15, // .dynstr
        3,
        2,
        DYNSTR_OFF,
        strings.len(),
        0,
        1,
        0,
    );
    write_section(
        &mut image,
        4,
        23, // .shstrtab
        3,
        0,
        SHSTRTAB_OFF,
        section_names.len(),
        0,
        1,
        0,
    );
    image
}

#[allow(clippy::too_many_arguments)] // one parameter per ELF section header field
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
    let base = SECTION_HEADERS_OFF + index * 64;
    put_u32(image, base, name);
    put_u32(image, base + 4, kind);
    put_u64(image, base + 8, flags);
    put_u64(image, base + 16, offset as u64);
    put_u64(image, base + 24, offset as u64);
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
