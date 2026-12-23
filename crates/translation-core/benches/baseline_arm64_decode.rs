use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};

// Self-contained decode for the benchmark (no dependency on crate modules).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arm64Instruction {
    Add { rd: u8, rn: u8, rm: u8 },
    Sub { rd: u8, rn: u8, rm: u8 },
    MovRegister { rd: u8, rm: u8 },
    MovImmediate { rd: u8, immediate: u64 },
    Return,
}

fn decode(word: u32, _offset: usize) -> Result<Arm64Instruction, ()> {
    let rd = (word & 0x1f) as u8;
    let rn = ((word >> 5) & 0x1f) as u8;
    let rm = ((word >> 16) & 0x1f) as u8;

    if rd >= 8 || rn >= 8 || rm >= 8 {
        return Err(());
    }

    if word & 0xffff_fc1f == 0xd65f_0000 {
        if rn == 30 {
            return Ok(Arm64Instruction::Return);
        }
        return Err(());
    }

    let opc = (word >> 29) & 0x3;
    let logical_group = (word >> 24) & 0x1f;
    if (word >> 31) == 1 && opc == 0b01 && logical_group == 0b0_1010 && rn == 31 {
        return Ok(Arm64Instruction::MovRegister { rd, rm });
    }

    let arith_group = (word >> 24) & 0x1f;
    let shift = (word >> 22) & 0x3;
    let bit_21 = (word >> 21) & 1;
    let imm6 = (word >> 10) & 0x3f;
    if (word >> 31) == 1 && arith_group == 0b0_1011 && shift == 0 && bit_21 == 0 && imm6 == 0 {
        let op = (word >> 30) & 1;
        return Ok(if op == 0 {
            Arm64Instruction::Add { rd, rn, rm }
        } else {
            Arm64Instruction::Sub { rd, rn, rm }
        });
    }

    let move_group = (word >> 23) & 0x3f;
    let hw = (word >> 21) & 0x3;
    if (word >> 31) == 1 && move_group == 0b100101 && hw == 0 {
        let immediate = u64::from((word >> 5) & 0xffff);
        return Ok(Arm64Instruction::MovImmediate { rd, immediate });
    }

    Err(())
}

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
