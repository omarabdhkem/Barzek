//! End-to-end proof: a synthetic ARM64 shared object is loaded through the
//! exported `NativeBridgeItf` callbacks, its `add` function is translated on
//! demand, and the resulting trampoline is executed on the x86_64 host.
//!
//! The fixture is a real little-endian ELF64 `ET_DYN` object for
//! `EM_AARCH64` with one `PT_LOAD` segment, one `PT_DYNAMIC` segment, a
//! `.dynsym`/`.dynstr` pair, and a SysV `.hash` table. It is never executed
//! natively: the guest image is data and only translated x86_64 code runs.

use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;

use proxy_bridge::abi::{NativeBridgeCallbacks, native_bridge_itf};

const FILE_LEN: usize = 0x700;
const TEXT_OFF: usize = 0x200;
const ADD_OFF: usize = 0x200;
const DIV_OFF: usize = 0x208;
const STORE_OFF: usize = 0x210;
const DYNSTR_OFF: usize = 0x300;
const DYNSYM_OFF: usize = 0x310;
const HASH_OFF: usize = 0x370;
const DYNAMIC_OFF: usize = 0x390;
const SHSTRTAB_OFF: usize = 0x400;
const SECTION_HEADERS_OFF: usize = 0x440;
const SECTION_HEADER_COUNT: usize = 7;
const PROGRAM_HEADER_COUNT: usize = 2;

const ET_DYN: u16 = 3;
const EM_AARCH64: u16 = 183;

fn error_text(itf: &NativeBridgeCallbacks) -> String {
    let get_error = itf.get_error.expect("getError is part of the v3 interface");
    // SAFETY: getError returns a live thread-local NUL-terminated string.
    unsafe { CStr::from_ptr(get_error()) }
        .to_string_lossy()
        .into_owned()
}

#[test]
fn loads_translates_and_executes_an_aarch64_function() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("libsynthetic_arm64.so");
    std::fs::write(&path, synthetic_aarch64_library()).unwrap();
    let path_c = CString::new(path.as_os_str().as_bytes()).unwrap();

    // SAFETY: the C-defined interface object is initialized at load time and
    // only read here.
    let itf = unsafe { &*native_bridge_itf() };
    assert_eq!(itf.version, 3, "the supported contract is version 3");

    let get_error = itf.get_error.unwrap();
    let error_text = || {
        // SAFETY: getError returns a live thread-local NUL-terminated string.
        unsafe { CStr::from_ptr(get_error()) }
            .to_string_lossy()
            .into_owned()
    };

    let initialize = itf.initialize.unwrap();
    let instruction_set = CString::new("arm64").unwrap();
    // SAFETY: null runtime callbacks/private dir are accepted; the
    // instruction set is a valid C string.
    assert!(unsafe { initialize(std::ptr::null(), std::ptr::null(), instruction_set.as_ptr(),) });

    let is_compatible_with = itf.is_compatible_with.unwrap();
    // SAFETY: plain scalar arguments.
    assert!(unsafe { is_compatible_with(3) });
    // The v4-v6 layout exists, but those features are not advertised.
    assert!(!unsafe { is_compatible_with(6) });

    let is_supported = itf.is_supported.unwrap();
    // SAFETY: `path_c` is a valid NUL-terminated path.
    assert!(unsafe { is_supported(path_c.as_ptr()) });
    println!("initialize(\"arm64\") -> true");
    println!("isCompatibleWith(3) -> true, isCompatibleWith(6) -> false");
    println!("isSupported(libsynthetic_arm64.so) -> true");

    let load_library = itf.load_library.unwrap();
    // SAFETY: `path_c` is a valid NUL-terminated path; flags are ignored.
    let handle = unsafe { load_library(path_c.as_ptr(), 0) };
    assert!(!handle.is_null(), "loadLibrary failed: {}", error_text());
    println!("loadLibrary(libsynthetic_arm64.so) -> {handle:p}");

    let get_trampoline = itf.get_trampoline.unwrap();
    let add_name = CString::new("add").unwrap();
    let shorty = CString::new("JJJ").unwrap();
    // SAFETY: the handle came from loadLibrary and the strings are valid.
    let trampoline = unsafe { get_trampoline(handle, add_name.as_ptr(), shorty.as_ptr(), 3) };
    assert!(
        !trampoline.is_null(),
        "getTrampoline failed: {}",
        error_text()
    );

    // The trampoline follows the System V ABI: two u64 arguments, u64 in RAX.
    let add: unsafe extern "C" fn(u64, u64) -> u64 = unsafe {
        // SAFETY: the reference backend emitted `add rax-able regs; ret`
        // for `add x0, x0, x1; ret`, which matches this signature.
        std::mem::transmute(trampoline)
    };
    println!("getTrampoline(handle, \"add\", \"JJJ\") -> {trampoline:p}");
    // SAFETY: the generated code only performs an integer addition.
    let sum = unsafe { add(20, 22) };
    println!("add(20, 22) -> {sum}");
    assert_eq!(sum, 42);
    // SAFETY: same call with edge values.
    assert_eq!(unsafe { add(0, 0) }, 0);
    assert_eq!(unsafe { add(u64::MAX, 1) }, 0, "wrapping 64-bit addition");
    // A guest can legitimately return `u64::MAX`; the value alone is not a
    // failure signal, and getError stays clear.
    assert_eq!(unsafe { add(u64::MAX, 0) }, u64::MAX);
    assert_eq!(error_text(), "no error");

    // Trampolines are cached per (handle, symbol).
    // SAFETY: same valid arguments as above.
    let again = unsafe { get_trampoline(handle, add_name.as_ptr(), shorty.as_ptr(), 3) };
    assert_eq!(again, trampoline);

    // A function outside the documented subset fails cleanly and reports why.
    let div_name = CString::new("div").unwrap();
    // SAFETY: same valid arguments as above.
    let unsupported = unsafe { get_trampoline(handle, div_name.as_ptr(), shorty.as_ptr(), 3) };
    assert!(unsupported.is_null());
    let error = error_text();
    // Two lines, because the error text is long enough to scroll the README's
    // transcript block sideways in the repository's own column.
    println!("getTrampoline(handle, \"div\", \"JJJ\") -> refused:");
    println!("  {error}");
    assert!(
        error.contains("unsupported ARM64 instruction"),
        "unexpected error: {error}"
    );

    // A missing symbol also fails cleanly.
    let missing = CString::new("missing").unwrap();
    // SAFETY: same valid arguments as above.
    assert!(unsafe { get_trampoline(handle, missing.as_ptr(), shorty.as_ptr(), 3) }.is_null());

    let unload_library = itf.unload_library.unwrap();
    // SAFETY: the handle is owned by the bridge and is unloaded once.
    assert_eq!(unsafe { unload_library(handle) }, 0);
    // SAFETY: a second unload of the same (now stale) handle must fail.
    assert_eq!(unsafe { unload_library(handle) }, -1);
    println!("unloadLibrary(handle) -> 0, then -1 for the stale handle");
}

#[test]
fn translated_trampoline_stores_to_guest_memory() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("libsynthetic_arm64.so");
    std::fs::write(&path, synthetic_aarch64_library()).unwrap();
    let path_c = CString::new(path.as_os_str().as_bytes()).unwrap();

    // SAFETY: the C-defined interface object is initialized at load time and
    // only read here.
    let itf = unsafe { &*native_bridge_itf() };
    let initialize = itf.initialize.unwrap();
    let instruction_set = CString::new("arm64").unwrap();
    // SAFETY: null runtime callbacks/private dir are accepted; the
    // instruction set is a valid C string.
    assert!(unsafe { initialize(std::ptr::null(), std::ptr::null(), instruction_set.as_ptr(),) });

    let load_library = itf.load_library.unwrap();
    // SAFETY: `path_c` is a valid NUL-terminated path; flags are ignored.
    let handle = unsafe { load_library(path_c.as_ptr(), 0) };
    assert!(!handle.is_null());
    let get_trampoline = itf.get_trampoline.unwrap();
    let store_name = CString::new("store").unwrap();
    let shorty = CString::new("VJJ").unwrap();
    // SAFETY: the handle came from loadLibrary and the strings are valid.
    let trampoline = unsafe { get_trampoline(handle, store_name.as_ptr(), shorty.as_ptr(), 3) };
    let get_error = itf.get_error.unwrap();
    // SAFETY: getError returns a live thread-local NUL-terminated string.
    let error = unsafe { CStr::from_ptr(get_error()) }
        .to_string_lossy()
        .into_owned();
    assert!(!trampoline.is_null(), "getTrampoline failed: {error}");

    let store: unsafe extern "C" fn(u64, u64) = unsafe {
        // SAFETY: `store` takes two guest integer arguments and returns void.
        std::mem::transmute(trampoline)
    };
    // The translated trampoline creates a zeroed guest stack for this call.
    // SAFETY: this address is within the trampoline's per-call stack mapping.
    unsafe { store(0x7fff_0000_0000 - 8, 0x0123_4567_89ab_cdef) };
    // SAFETY: getError returns a live thread-local NUL-terminated string.
    let error = unsafe { CStr::from_ptr(get_error()) }
        .to_string_lossy()
        .into_owned();
    assert_eq!(error, "no error");
    let unload_library = itf.unload_library.unwrap();
    // SAFETY: the handle is owned by the bridge and is unloaded once.
    assert_eq!(unsafe { unload_library(handle) }, 0);
}

#[test]
fn trampoline_failures_return_max_and_are_distinguished_by_get_error() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("libsynthetic_arm64.so");
    std::fs::write(&path, synthetic_aarch64_library()).unwrap();
    let path_c = CString::new(path.as_os_str().as_bytes()).unwrap();

    // SAFETY: the C-defined interface object is initialized at load time and
    // only read here.
    let itf = unsafe { &*native_bridge_itf() };
    let initialize = itf.initialize.unwrap();
    let instruction_set = CString::new("arm64").unwrap();
    // SAFETY: null runtime callbacks/private dir are accepted; the
    // instruction set is a valid C string.
    assert!(unsafe { initialize(std::ptr::null(), std::ptr::null(), instruction_set.as_ptr()) });

    let load_library = itf.load_library.unwrap();
    // SAFETY: `path_c` is a valid NUL-terminated path; flags are ignored.
    let handle = unsafe { load_library(path_c.as_ptr(), 0) };
    assert!(!handle.is_null(), "loadLibrary failed: {}", error_text(itf));

    let get_trampoline = itf.get_trampoline.unwrap();
    let add_name = CString::new("add").unwrap();
    let store_name = CString::new("store").unwrap();
    let add_shorty = CString::new("JJJ").unwrap();
    let store_shorty = CString::new("VJJ").unwrap();
    // SAFETY: the handle came from loadLibrary and the strings are valid.
    let add_entry = unsafe {
        get_trampoline(
            handle,
            add_name.as_ptr(),
            add_shorty.as_ptr(),
            add_shorty.as_bytes().len() as u32,
        )
    };
    assert!(
        !add_entry.is_null(),
        "getTrampoline(add) failed: {}",
        error_text(itf)
    );
    // SAFETY: same handle and valid NUL-terminated strings.
    let store_entry = unsafe {
        get_trampoline(
            handle,
            store_name.as_ptr(),
            store_shorty.as_ptr(),
            store_shorty.as_bytes().len() as u32,
        )
    };
    assert!(
        !store_entry.is_null(),
        "getTrampoline(store) failed: {}",
        error_text(itf)
    );

    // A guest function may legitimately return `u64::MAX`; that call is a
    // success and getError reports no error.
    // SAFETY: `add` takes two u64 arguments and returns guest X0 in RAX.
    let add: unsafe extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(add_entry) };
    // SAFETY: the generated code only performs integer addition.
    assert_eq!(unsafe { add(u64::MAX, 0) }, u64::MAX);
    assert_eq!(error_text(itf), "no error");

    // A failing guest store returns the same sentinel value, but sets
    // getError; only getError distinguishes the failure from a successful
    // `u64::MAX` result.
    // SAFETY: `store` takes the guest address and value, and returns guest
    // X0 in RAX after str x1, [x0]; ret.
    let store: unsafe extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(store_entry) };
    // SAFETY: this address is outside the trampoline's per-call guest stack.
    assert_eq!(unsafe { store(0x1000, 0xdead_beef) }, u64::MAX);
    let error = error_text(itf);
    assert!(
        error.contains("fault") && error.contains("memory"),
        "failed trampoline call must set a guest memory fault error: {error}"
    );

    // The previous failure does not poison later successful calls.
    // SAFETY: same `add` signature as above.
    assert_eq!(unsafe { add(20, 22) }, 42);
    assert_eq!(error_text(itf), "no error");

    let unload_library = itf.unload_library.unwrap();
    // SAFETY: the handle is owned by the bridge and is unloaded once.
    assert_eq!(unsafe { unload_library(handle) }, 0);
}

#[test]
fn rejects_paths_that_are_not_arm64_shared_objects() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("not_arm64.so");
    std::fs::write(&path, b"plain text, not an ELF").unwrap();
    let path_c = CString::new(path.as_os_str().as_bytes()).unwrap();

    // SAFETY: the interface object is initialized and only read.
    let itf = unsafe { &*native_bridge_itf() };
    let is_supported = itf.is_supported.unwrap();
    // SAFETY: `path_c` is a valid NUL-terminated path.
    assert!(!unsafe { is_supported(path_c.as_ptr()) });

    let load_library = itf.load_library.unwrap();
    // SAFETY: same valid path.
    let handle = unsafe { load_library(path_c.as_ptr(), 0) };
    assert!(handle.is_null());
    let get_error = itf.get_error.unwrap();
    // SAFETY: getError returns a live thread-local string.
    let error = unsafe { CStr::from_ptr(get_error()) }.to_str().unwrap();
    assert!(error.contains("loadLibrary"), "unexpected error: {error}");
}

/// Build the synthetic ARM64 shared object described in the module docs.
fn synthetic_aarch64_library() -> Vec<u8> {
    let mut image = vec![0u8; FILE_LEN];

    // ELF header.
    image[..4].copy_from_slice(b"\x7fELF");
    image[4] = 2; // ELFCLASS64
    image[5] = 1; // ELFDATA2LSB
    image[6] = 1; // EV_CURRENT
    put_u16(&mut image, 16, ET_DYN);
    put_u16(&mut image, 18, EM_AARCH64);
    put_u32(&mut image, 20, 1);
    put_u64(&mut image, 24, ADD_OFF as u64); // e_entry
    put_u64(&mut image, 32, 64); // e_phoff
    put_u64(&mut image, 40, SECTION_HEADERS_OFF as u64);
    put_u16(&mut image, 52, 64); // e_ehsize
    put_u16(&mut image, 54, 56); // e_phentsize
    put_u16(&mut image, 56, PROGRAM_HEADER_COUNT as u16);
    put_u16(&mut image, 58, 64); // e_shentsize
    put_u16(&mut image, 60, SECTION_HEADER_COUNT as u16);
    put_u16(&mut image, 62, 6); // e_shstrndx

    // PT_LOAD: the whole file at virtual address 0 (identity mapping).
    let load = 64;
    put_u32(&mut image, load, 1); // PT_LOAD
    put_u32(&mut image, load + 4, 5); // PF_R | PF_X
    put_u64(&mut image, load + 8, 0); // p_offset
    put_u64(&mut image, load + 16, 0); // p_vaddr
    put_u64(&mut image, load + 32, FILE_LEN as u64); // p_filesz
    put_u64(&mut image, load + 40, FILE_LEN as u64); // p_memsz
    put_u64(&mut image, load + 48, 0x1000); // p_align

    // PT_DYNAMIC.
    let dynamic = 64 + 56;
    put_u32(&mut image, dynamic, 2); // PT_DYNAMIC
    put_u32(&mut image, dynamic + 4, 6); // PF_R | PF_W
    put_u64(&mut image, dynamic + 8, DYNAMIC_OFF as u64);
    put_u64(&mut image, dynamic + 16, DYNAMIC_OFF as u64);
    put_u64(&mut image, dynamic + 32, 96); // p_filesz
    put_u64(&mut image, dynamic + 40, 96); // p_memsz
    put_u64(&mut image, dynamic + 48, 8); // p_align

    // .text: add x0, x0, x1; ret; <an SVE word>; ret; str x1, [x0]; ret
    //
    // The `div` symbol carries an SVE word (0x04e0e3e0, from libunwind's ZA
    // code) because this test pins the refusal path, and a fixture that pins
    // "unsupported" has to name an instruction the engine will never support:
    // this engine targets baseline AArch64, and SVE and SME are out of scope
    // permanently. The word used to be `sdiv`, which the engine learned, and the
    // test then expired for exactly that reason rather than for a defect.
    put_u32(&mut image, ADD_OFF, 0x8b01_0000);
    put_u32(&mut image, ADD_OFF + 4, 0xd65f_03c0);
    put_u32(&mut image, DIV_OFF, 0x04e0_e3e0);
    put_u32(&mut image, DIV_OFF + 4, 0xd65f_03c0);
    put_u32(&mut image, STORE_OFF, 0xf900_0001);
    put_u32(&mut image, STORE_OFF + 4, 0xd65f_03c0);

    // .dynstr: "\0add\0div\0store\0"
    image[DYNSTR_OFF..DYNSTR_OFF + 15].copy_from_slice(b"\0add\0div\0store\0");

    // .dynsym: null entry, add, div, store.
    write_symbol(&mut image, 0, 0, 0, 0, 0);
    write_symbol(&mut image, 1, 1, 1, ADD_OFF as u64, 8);
    write_symbol(&mut image, 2, 5, 1, DIV_OFF as u64, 8);
    write_symbol(&mut image, 3, 9, 1, STORE_OFF as u64, 8);

    // .hash: one bucket links the three exported symbols.
    put_u32(&mut image, HASH_OFF, 1);
    put_u32(&mut image, HASH_OFF + 4, 4);
    put_u32(&mut image, HASH_OFF + 8, 1);
    put_u32(&mut image, HASH_OFF + 12, 0);
    put_u32(&mut image, HASH_OFF + 16, 2);
    put_u32(&mut image, HASH_OFF + 20, 3);
    put_u32(&mut image, HASH_OFF + 24, 0);

    // .dynamic: DT_HASH, DT_STRTAB, DT_SYMTAB, DT_STRSZ, DT_SYMENT, DT_NULL.
    let entries = [
        (4u64, HASH_OFF as u64),
        (5, DYNSTR_OFF as u64),
        (6, DYNSYM_OFF as u64),
        (10, 15),
        (11, 24),
        (0, 0),
    ];
    for (index, (tag, value)) in entries.into_iter().enumerate() {
        put_u64(&mut image, DYNAMIC_OFF + index * 16, tag);
        put_u64(&mut image, DYNAMIC_OFF + index * 16 + 8, value);
    }

    // .shstrtab.
    let section_names = b"\0.text\0.dynsym\0.dynstr\0.hash\0.dynamic\0.shstrtab\0";
    image[SHSTRTAB_OFF..SHSTRTAB_OFF + section_names.len()].copy_from_slice(section_names);

    // Section headers: null, .text, .dynsym, .dynstr, .hash, .dynamic, .shstrtab.
    let sections = [
        (0u32, 0u32, 0u64, 0u64, 0usize, 0u32, 0u32, 0u64, 0usize),
        (1, 1, 6, TEXT_OFF as u64, 24, 0, 0, 4, 0), // .text
        (7, 11, 2, DYNSYM_OFF as u64, 96, 3, 1, 8, 24), // .dynsym
        (15, 3, 2, DYNSTR_OFF as u64, 15, 0, 0, 1, 0), // .dynstr
        (23, 5, 2, HASH_OFF as u64, 28, 2, 0, 4, 0), // .hash
        (29, 6, 3, DYNAMIC_OFF as u64, 96, 3, 0, 8, 16), // .dynamic
        (
            38,
            3,
            0,
            SHSTRTAB_OFF as u64,
            section_names.len(),
            0,
            0,
            1,
            0,
        ), // .shstrtab
    ];
    for (index, section) in sections.into_iter().enumerate() {
        let base = SECTION_HEADERS_OFF + index * 64;
        let (name, kind, flags, address, size, link, info, align, entry_size) = section;
        put_u32(&mut image, base, name);
        put_u32(&mut image, base + 4, kind);
        put_u64(&mut image, base + 8, flags);
        put_u64(&mut image, base + 16, address);
        put_u64(&mut image, base + 24, address); // file offset == vaddr
        put_u64(&mut image, base + 32, size as u64);
        put_u32(&mut image, base + 40, link);
        put_u32(&mut image, base + 44, info);
        put_u64(&mut image, base + 48, align);
        put_u64(&mut image, base + 56, entry_size as u64);
    }

    image
}

fn write_symbol(image: &mut [u8], index: usize, name: u32, section: u16, value: u64, size: u64) {
    let base = DYNSYM_OFF + index * 24;
    put_u32(image, base, name);
    if name != 0 {
        image[base + 4] = 0x12; // STB_GLOBAL | STT_FUNC
    }
    put_u16(image, base + 6, section);
    put_u64(image, base + 8, value);
    put_u64(image, base + 16, size);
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
