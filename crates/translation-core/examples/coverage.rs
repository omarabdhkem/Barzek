//! Static decoder coverage of the executable sections of an AArch64 ELF64.
//! Usage: cargo run -p translation-core --example coverage -- lib.so [--all]
use std::collections::HashMap;
use translation_core::{TranslationError, arm64::decode};

fn le(d: &[u8], off: usize, n: usize) -> Option<u64> {
    let b = d.get(off..off.checked_add(n)?)?;
    Some(b.iter().rev().fold(0, |v, &x| (v << 8) | u64::from(x)))
}

fn run(d: &[u8], all: bool) -> Option<()> {
    if d.get(..6)? != b"\x7fELF\x02\x01" || le(d, 18, 2)? != 183 {
        return None;
    }
    let shoff = usize::try_from(le(d, 0x28, 8)?).ok()?;
    let (entsize, count) = (le(d, 0x3a, 2)? as usize, le(d, 0x3c, 2)? as usize);
    let (mut total, mut ok, mut bad_reg) = (0u64, 0u64, 0u64);
    let mut missing: HashMap<u32, (u64, u32)> = HashMap::new();
    for i in 0..count {
        let sh = shoff.checked_add(i.checked_mul(entsize)?)?;
        // SHF_EXECINSTR, skipping SHT_NOBITS
        if le(d, sh.checked_add(8)?, 8)? & 4 == 0 || le(d, sh.checked_add(4)?, 4)? == 8 {
            continue;
        }
        let start = usize::try_from(le(d, sh.checked_add(24)?, 8)?).ok()?;
        let size = usize::try_from(le(d, sh.checked_add(32)?, 8)?).ok()?;
        let code = d.get(start..start.checked_add(size)?)?;
        for (n, w) in code.as_chunks::<4>().0.iter().enumerate() {
            let word = u32::from_le_bytes(*w);
            total += 1;
            match decode(word, n * 4) {
                Ok(_) => ok += 1,
                Err(TranslationError::UnsupportedRegister { .. }) => bad_reg += 1,
                // group by the top 11 bits (rough opcode class)
                Err(_) => missing.entry(word >> 21).or_insert((0, word)).0 += 1,
            }
        }
    }
    if total == 0 {
        return None;
    }
    let pct = |n: u64| n as f64 * 100.0 / total as f64;
    println!("instructions: {total}");
    println!("decoded: {:.1}%", pct(ok));
    println!("unsupported register: {:.1}%", pct(bad_reg));
    println!("unsupported instruction: {:.1}%", pct(total - ok - bad_reg));
    let mut top: Vec<_> = missing.into_values().collect();
    top.sort_unstable_by(|a, b| b.cmp(a));
    println!("top missing classes (count, sample word):");
    let shown = if all { top.len() } else { 15 };
    for &(n, word) in top.iter().take(shown) {
        println!("  {n:>8}  {word:#010x}");
    }
    let (mut simd, mut system, mut exclusive, mut other) = (0u64, 0u64, 0u64, 0u64);
    for &(n, word) in &top {
        if matches!((word >> 25) & 0xF, 7 | 15) {
            simd += n;
        } else if (word & 0xFF000000) == 0xD5000000 {
            system += n;
        } else if (word & 0x3B000000) == 0x08000000 {
            exclusive += n;
        } else {
            other += n;
        }
    }
    let undecoded = simd + system + exclusive + other;
    let upct = |n: u64| {
        if undecoded == 0 {
            0.0
        } else {
            n as f64 * 100.0 / undecoded as f64
        }
    };
    println!("undecoded breakdown:");
    for (name, count) in [
        ("SIMD/FP", simd),
        ("system/MRS/hint", system),
        ("exclusive/atomic", exclusive),
        ("other", other),
    ] {
        println!("  {name}: {count} ({:.1}%)", upct(count));
    }
    Some(())
}

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: coverage <aarch64.so>");
        std::process::exit(2);
    };
    let all = std::env::args().nth(2).as_deref() == Some("--all");
    let data = std::fs::read(&path).expect("cannot read file");
    if run(&data, all).is_none() {
        eprintln!("not a valid AArch64 ELF64 with executable sections");
        std::process::exit(1);
    }
}
