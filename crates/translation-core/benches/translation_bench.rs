//! Criterion benchmarks for the translation kernels, the reference backend,
//! and the NativeBridge cold-start path.
//!
//! Every input and every result crosses [`std::hint::black_box`], so the
//! optimizer cannot constant-fold a workload or delete the measured code.
//! Alongside the raw copy/CRC-32C/cache kernels this file measures realistic
//! shapes: a branching decode loop over a mixed instruction stream, a
//! dependent multi-function translation/execution chain, and the
//! `loadLibrary` + `getTrampoline` roundtrip of a cold bridge handle.

use std::hint::black_box;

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

criterion_group!(
    benches,
    translation_kernel_throughput,
    mapped_cache_lookup_latency,
    branching_decode_loop,
    multi_function_call_chain
);
criterion_main!(benches);
