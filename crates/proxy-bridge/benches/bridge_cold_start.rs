//! The Android bridge's cold-start path: `loadLibrary` + `getTrampoline` on a
//! fresh handle, which forces the loader to re-read and re-parse the ELF and the
//! translator to produce a new trampoline on every iteration.
//!
//! It lives here rather than in `translation-core` because it measures the
//! bridge, and the engine must not name its consumers. The synthetic library it
//! loads is built below, so the benchmark needs no fixture on disk.

use std::ffi::CString;
use std::hint::black_box;
use std::os::unix::ffi::OsStrExt;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};

fn synthetic_aarch64_library() -> Vec<u8> {
    const FILE_LEN: usize = 0x2c0;
    const TEXT: usize = 0x100;
    const DYNSTR: usize = 0x120;
    const DYNSYM: usize = 0x128;
    const SHSTRTAB: usize = 0x158;
    const SECTIONS: usize = 0x180;

    let mut image = vec![0u8; FILE_LEN];
    image[..4].copy_from_slice(b"\x7fELF");
    image[4] = 2; // ELFCLASS64
    image[5] = 1; // ELFDATA2LSB
    image[6] = 1; // EV_CURRENT
    put_u16(&mut image, 16, 3); // ET_DYN
    put_u16(&mut image, 18, 183); // EM_AARCH64
    put_u32(&mut image, 20, 1);
    put_u64(&mut image, 32, 64); // e_phoff
    put_u64(&mut image, 40, SECTIONS as u64); // e_shoff
    put_u16(&mut image, 52, 64); // e_ehsize
    put_u16(&mut image, 54, 56); // e_phentsize
    put_u16(&mut image, 56, 1); // e_phnum
    put_u16(&mut image, 58, 64); // e_shentsize
    put_u16(&mut image, 60, 5); // e_shnum
    put_u16(&mut image, 62, 4); // e_shstrndx

    // One PT_LOAD mapping the whole file read/execute at address 0.
    put_u32(&mut image, 64, 1); // PT_LOAD
    put_u32(&mut image, 68, 5); // PF_R | PF_X
    put_u64(&mut image, 72, 0); // p_offset
    put_u64(&mut image, 80, 0); // p_vaddr
    put_u64(&mut image, 96, FILE_LEN as u64); // p_filesz
    put_u64(&mut image, 104, FILE_LEN as u64); // p_memsz
    put_u64(&mut image, 112, 0x1000); // p_align

    put_u32(&mut image, TEXT, 0x8b01_0000); // add x0, x0, x1
    put_u32(&mut image, TEXT + 4, 0xd65f_03c0); // ret

    image[DYNSTR..DYNSTR + 5].copy_from_slice(b"\0add\0");
    // .dynsym entry 1: add, global function, defined in section 1 (.text).
    let symbol = DYNSYM + 24;
    put_u32(&mut image, symbol, 1); // st_name
    image[symbol + 4] = 0x12; // STB_GLOBAL | STT_FUNC
    put_u16(&mut image, symbol + 6, 1); // st_shndx
    put_u64(&mut image, symbol + 8, TEXT as u64); // st_value
    put_u64(&mut image, symbol + 16, 8); // st_size

    let names = b"\0.text\0.dynsym\0.dynstr\0.shstrtab\0";
    image[SHSTRTAB..SHSTRTAB + names.len()].copy_from_slice(names);

    // Section headers: null, .text, .dynsym, .dynstr, .shstrtab.
    write_section(&mut image, SECTIONS, 0, 0, 0, 0, 0, 0, 0, 0);
    write_section(&mut image, SECTIONS + 64, 1, 1, 6, TEXT, 8, 0, 0, 4);
    write_section(&mut image, SECTIONS + 128, 7, 11, 2, DYNSYM, 48, 3, 1, 8);
    write_section(&mut image, SECTIONS + 192, 15, 3, 2, DYNSTR, 5, 0, 0, 1);
    write_section(
        &mut image,
        SECTIONS + 256,
        23,
        3,
        0,
        SHSTRTAB,
        names.len(),
        0,
        0,
        1,
    );
    image
}

#[allow(clippy::too_many_arguments)] // one parameter per ELF section header field
fn write_section(
    image: &mut [u8],
    base: usize,
    name: u32,
    kind: u32,
    flags: u64,
    address: usize,
    size: usize,
    link: u32,
    info: u32,
    align: u64,
) {
    put_u32(image, base, name);
    put_u32(image, base + 4, kind);
    put_u64(image, base + 8, flags);
    put_u64(image, base + 16, address as u64);
    put_u64(image, base + 24, address as u64);
    put_u64(image, base + 32, size as u64);
    put_u32(image, base + 40, link);
    put_u32(image, base + 44, info);
    put_u64(image, base + 48, align);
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

/// Cold-start NativeBridge roundtrip: a fresh handle forces the loader to
/// re-read and re-parse the ELF and the translator to produce a new trampoline
/// on every iteration (trampolines are cached per handle).
fn cold_start_load_library(criterion: &mut Criterion) {
    use proxy_bridge::native_bridge::{
        oem_nb_get_trampoline, oem_nb_initialize, oem_nb_load_library, oem_nb_unload_library,
    };

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("libbench_arm64.so");
    std::fs::write(&path, synthetic_aarch64_library()).unwrap();
    let path = CString::new(path.as_os_str().as_bytes()).unwrap();
    let instruction_set = CString::new("arm64").unwrap();
    let symbol = CString::new("add").unwrap();
    let shorty = CString::new("JJJ").unwrap();

    // SAFETY: every pointer is null or a valid NUL-terminated string that
    // outlives the benchmark; `initialize` is idempotent.
    unsafe {
        assert!(oem_nb_initialize(
            std::ptr::null(),
            std::ptr::null(),
            instruction_set.as_ptr(),
        ));
    }

    let mut group = criterion.benchmark_group("cold-start-native-bridge");
    group.sample_size(10);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(2));
    group.bench_function("loadLibrary-getTrampoline-unload", |bencher| {
        bencher.iter(|| {
            // SAFETY: the path is a valid C string; flags are ignored. Each
            // handle is unloaded exactly once at the end of the iteration.
            unsafe {
                let handle = oem_nb_load_library(black_box(path.as_ptr()), black_box(0));
                assert!(!handle.is_null(), "benchmark fixture failed to load");
                let trampoline = oem_nb_get_trampoline(
                    black_box(handle),
                    black_box(symbol.as_ptr()),
                    black_box(shorty.as_ptr()),
                    black_box(3),
                );
                assert!(
                    !trampoline.is_null(),
                    "benchmark fixture failed to translate"
                );
                black_box(trampoline);
                black_box(oem_nb_unload_library(black_box(handle)));
            }
        });
    });
    group.finish();
}

criterion_group!(benches, cold_start_load_library);
criterion_main!(benches);
