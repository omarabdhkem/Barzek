//! Criterion benchmarks for the translation kernels, the reference backend,
//! and the NativeBridge cold-start path.
//!
//! Every input and every result crosses [`std::hint::black_box`], so the
//! optimizer cannot constant-fold a workload or delete the measured code.
//! Alongside the raw copy/CRC-32C/cache kernels this file measures realistic
//! shapes: a branching decode loop over a mixed instruction stream, a
//! dependent multi-function translation/execution chain, and the
//! `loadLibrary` + `getTrampoline` roundtrip of a cold bridge handle.

use std::ffi::CString;
use std::hint::black_box;
use std::os::unix::ffi::OsStrExt;
use std::time::Duration;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use translation_core::arm64::{Arm64Instruction, decode};
use translation_core::backend::{ReferenceBackend, TranslationBackend, TranslationRequest};
use translation_core::code_cache::{CodeCache, ElfDigest};
use translation_core::exec_mem::ExecutableCode;
use translation_core::simd_bridge::{copy_bytes, crc32c};

fn translation_kernel_throughput(criterion: &mut Criterion) {
    let source = vec![0x5a; 1024 * 1024];
    let mut destination = vec![0; source.len()];
    let mut group = criterion.benchmark_group("translation-kernel-throughput");
    group.throughput(Throughput::Bytes(source.len() as u64));
    group.bench_function("copy-1mib", |bencher| {
        bencher.iter(|| {
            let copied = copy_bytes(black_box(&source), black_box(&mut destination));
            black_box(copied).unwrap();
            black_box(&destination);
        });
    });
    group.bench_function("crc32c-1mib", |bencher| {
        bencher.iter(|| black_box(crc32c(black_box(!0), black_box(&source))));
    });
    group.finish();
}

fn mapped_cache_lookup_latency(criterion: &mut Criterion) {
    let directory = tempfile::tempdir().unwrap();
    let cache = CodeCache::new(directory.path(), "benchmark-backend");
    let elf_digest = ElfDigest::from_elf(b"benchmark ARM64 ELF input");
    cache.insert(elf_digest, &vec![0x90; 64 * 1024]).unwrap();

    criterion.bench_with_input(
        BenchmarkId::new("mapped-cache-lookup", "64-kib-code"),
        &cache,
        |bencher, cache| {
            bencher.iter(|| {
                let mapped = cache.lookup(black_box(elf_digest)).unwrap();
                black_box(mapped)
            })
        },
    );
}

/// A realistic ARM64 stream: arithmetic in the supported subset interleaved
/// with the branches, calls, and returns that dominate real functions.
fn mixed_instruction_stream(length: usize) -> Vec<u32> {
    let mut stream = Vec::with_capacity(length);
    for index in 0..length {
        let word = match index % 8 {
            0 => 0x8b01_0000,                                   // add x0, x0, x1
            1 => 0xcb02_0003,                                   // sub x3, x0, x2
            2 => 0xaa01_03e0,                                   // mov x0, x1
            3 => 0xd280_0540,                                   // movz x0, #42
            4 => 0x1400_0000 | (index as u32 & 0x3ff),          // b <offset> (unsupported)
            5 => 0x5400_0000 | ((index as u32 & 0xf) << 5) | 1, // b.ne (unsupported)
            6 => 0x9400_0000 | (index as u32 & 0x3ff),          // bl <offset> (unsupported)
            _ => 0xd65f_03c0,                                   // ret
        };
        stream.push(word);
    }
    stream
}

/// Branch-heavy decode: the accept/reject outcome of every instruction drives
/// an unpredictable host branch, the same shape as a translator's dispatch.
fn branching_decode_loop(criterion: &mut Criterion) {
    let stream = mixed_instruction_stream(4096);
    let mut group = criterion.benchmark_group("branching-decode-loop");
    group.throughput(Throughput::Bytes((stream.len() * 4) as u64));
    group.bench_function("decode-4k-mixed-instructions", |bencher| {
        bencher.iter(|| {
            let mut supported = 0u32;
            let mut rejected = 0u32;
            for (index, &word) in black_box(&stream).iter().enumerate() {
                match black_box(decode(black_box(word), black_box(index * 4))) {
                    Ok(
                        Arm64Instruction::Add { .. }
                        | Arm64Instruction::Sub { .. }
                        | Arm64Instruction::MovRegister { .. }
                        | Arm64Instruction::MovImmediate { .. }
                        | Arm64Instruction::Return,
                    ) => supported = supported.wrapping_add(1),
                    Ok(_) | Err(_) => rejected = rejected.wrapping_add(1),
                }
            }
            black_box((supported, rejected))
        });
    });
    group.finish();
}

fn function_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn translate_to_executable(words: &[u32]) -> ExecutableCode {
    let bytes = function_bytes(words);
    let block = ReferenceBackend::new()
        .translate(&TranslationRequest {
            code: &bytes,
            guest_address: 0,
        })
        .expect("benchmark functions are inside the reference subset");
    ExecutableCode::from_code(
        block
            .code()
            .expect("benchmark functions are translated natively"),
    )
    .expect("host accepts read/execute mappings")
}

/// Dependent multi-function chain: each translated function consumes the
/// previous result, so the measured latency is the real call chain, not four
/// independent calls.
fn multi_function_call_chain(criterion: &mut Criterion) {
    let functions: Vec<Vec<u32>> = vec![
        vec![0x8b01_0000, 0xd65f_03c0], // add x0, x0, x1; ret
        vec![0xcb01_0000, 0xd65f_03c0], // sub x0, x0, x1; ret
        vec![0xaa01_03e0, 0xd65f_03c0], // mov x0, x1; ret
        vec![0xd280_0540, 0xd65f_03c0], // movz x0, #42; ret
    ];

    let mut group = criterion.benchmark_group("multi-function-call-chain");
    group.bench_function("translate-4-functions", |bencher| {
        let backend = ReferenceBackend::new();
        let inputs: Vec<Vec<u8>> = functions
            .iter()
            .map(|words| function_bytes(words))
            .collect();
        bencher.iter(|| {
            for code in black_box(&inputs) {
                let block = backend
                    .translate(&TranslationRequest {
                        code: black_box(code),
                        guest_address: black_box(0),
                    })
                    .unwrap();
                black_box(block.code());
            }
        });
    });

    let executable: Vec<ExecutableCode> = functions
        .iter()
        .map(|words| translate_to_executable(words))
        .collect();
    let calls: Vec<extern "C" fn(u64, u64) -> u64> = executable
        .iter()
        .map(|code| {
            // SAFETY: each block was translated from the documented subset,
            // which follows the System V ABI (two integer arguments, X0/RAX
            // return), and `executable` keeps the read/execute mapping alive
            // for the whole benchmark.
            unsafe { std::mem::transmute(code.as_ptr()) }
        })
        .collect();

    group.bench_function("execute-4-function-chain", |bencher| {
        bencher.iter(|| {
            let mut accumulator = black_box(20u64);
            let right = black_box(22u64);
            for call in black_box(&calls) {
                accumulator = black_box(call(black_box(accumulator), black_box(right)));
            }
            black_box(accumulator)
        });
    });
    group.finish();
}

/// Minimal ARM64 `ET_DYN` image with one `PT_LOAD`, `.text` exporting
/// `add x0, x0, x1; ret`, a `.dynsym`/`.dynstr` pair and section headers.
/// It is data for the bridge, never executed natively.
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

criterion_group!(
    benches,
    translation_kernel_throughput,
    mapped_cache_lookup_latency,
    branching_decode_loop,
    multi_function_call_chain,
    cold_start_load_library
);
criterion_main!(benches);
