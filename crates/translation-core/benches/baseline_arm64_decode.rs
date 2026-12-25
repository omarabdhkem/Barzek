use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};

// Decode through the decoder the crate ships. Earlier this file carried its own
// copy of the decoder, so its numbers described a function nothing links.
use translation_core::arm64::decode;

/// A repeating ADD/SUB/MOVZ/RET pattern, `length` instructions long.
fn instruction_stream(length: usize) -> Vec<u32> {
    (0..length)
        .map(|i| match i % 4 {
            0 => 0x8b00_0000 | (i as u32 & 0x1f) | ((i as u32 & 0x1f0) << 5),
            1 => 0xcb00_0000 | ((i as u32 & 0x1f) << 5),
            2 => 0xd280_0000 | ((i as u32 & 0xffff) << 5),
            _ => 0xd65f_03c0,
        })
        .collect()
}

fn decode_stream(criterion: &mut Criterion, name: &str, stream: &[u32]) {
    let mut group = criterion.benchmark_group(format!("instruction-decode-{name}"));
    group.throughput(Throughput::Elements(stream.len() as u64));
    group.bench_function(format!("decode-{}-instructions", stream.len()), |bencher| {
        bencher.iter(|| {
            for (index, &word) in black_box(stream).iter().enumerate() {
                let _ = black_box(decode(black_box(word), black_box(index * 4)));
            }
        });
    });
    group.finish();
}

/// Measure deterministic instruction decode throughput (instructions/sec)
/// across small, medium, and large ARM64 instruction streams.
fn instruction_decode_throughput(criterion: &mut Criterion) {
    let small = instruction_stream(64);
    let medium = instruction_stream(256);
    let large = instruction_stream(1024);

    decode_stream(criterion, "small", &small);
    decode_stream(criterion, "medium", &medium);
    decode_stream(criterion, "large", &large);
}

criterion_group!(benches, instruction_decode_throughput);
criterion_main!(benches);
