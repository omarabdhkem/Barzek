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

/// Measure deterministic instruction decode throughput (instructions/sec)
/// across small, medium, and large ARM64 instruction streams.
fn instruction_decode_throughput(criterion: &mut Criterion) {
    let small = vec![
        0x8b01_0000, // ADD X0, X0, X1
        0xcb02_0003, // SUB X3, X0, X2
        0xd280_0540, // MOVZ X0, #42
        0xd65f_03c0, // RET
    ];

    let medium = {
        let mut v = Vec::with_capacity(256);
        for i in 0..256 {
            match i % 4 {
                0 => v.push(0x8b00_0000 | (i & 0x1f) | ((i & 0x1f0) << 5)),
                1 => v.push(0xcb00_0000 | ((i & 0x1f) << 5)),
                2 => v.push(0xd280_0000 | ((i & 0xffff) << 5)),
                3 => v.push(0xd65f_03c0),
                _ => unreachable!(),
            }
        }
        v
    };

    let large = {
        let mut v = Vec::with_capacity(1024);
        for i in 0..1024 {
            match i % 4 {
                0 => v.push(0x8b00_0000 | (i & 0x1f) | ((i & 0x1f0) << 5)),
                1 => v.push(0xcb00_0000 | ((i & 0x1f) << 5)),
                2 => v.push(0xd280_0000 | ((i & 0xffff) << 5)),
                3 => v.push(0xd65f_03c0),
                _ => unreachable!(),
            }
        }
        v
    };

    {
        let mut group = criterion.benchmark_group("instruction-decode-small");
        group.throughput(Throughput::Bytes(small.len() as u64));
        group.bench_function("decode-64-instructions", |bencher| {
            bencher.iter(|| {
                for &word in &small {
                    let _ = decode(word, 0);
                }
            });
        });
        group.finish();
    }

    {
        let mut group = criterion.benchmark_group("instruction-decode-medium");
        group.throughput(Throughput::Bytes(medium.len() as u64));
        group.bench_function("decode-256-instructions", |bencher| {
            bencher.iter(|| {
                for &word in &medium {
                    let _ = decode(word, 0);
                }
            });
        });
        group.finish();
    }

    {
        let mut group = criterion.benchmark_group("instruction-decode-large");
        group.throughput(Throughput::Bytes(large.len() as u64));
        group.bench_function("decode-1024-instructions", |bencher| {
            bencher.iter(|| {
                for &word in &large {
                    let _ = decode(word, 0);
                }
            });
        });
        group.finish();
    }
}

criterion_group!(benches, instruction_decode_throughput);
criterion_main!(benches);
