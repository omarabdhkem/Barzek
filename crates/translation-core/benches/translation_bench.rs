use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use translation_core::code_cache::{CodeCache, ElfDigest};
use translation_core::simd_bridge::{copy_bytes, crc32c};

fn translation_kernel_throughput(criterion: &mut Criterion) {
    let source = vec![0x5a; 1024 * 1024];
    let mut destination = vec![0; source.len()];
    let mut group = criterion.benchmark_group("translation-kernel-throughput");
    group.throughput(Throughput::Bytes(source.len() as u64));
    group.bench_function("copy-1mib", |bencher| {
        bencher.iter(|| {
            copy_bytes(black_box(&source), black_box(&mut destination)).unwrap();
        });
    });
    group.bench_function("crc32c-1mib", |bencher| {
        bencher.iter(|| black_box(crc32c(!0, black_box(&source))));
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
        |bencher, cache| bencher.iter(|| black_box(cache.lookup(elf_digest).unwrap())),
    );
}

criterion_group!(
    benches,
    translation_kernel_throughput,
    mapped_cache_lookup_latency
);
criterion_main!(benches);
