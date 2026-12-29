//! Count the addresses execution can enter that the code map does not name.
//!
//! Usage: map_entry_census <library.so> <rows.tsv> [fde-starts.txt]
//!
//! The rows are `address<TAB>file offset<TAB>size` for every defined FUNC
//! symbol, which is what the census tool feeds `code_map_from_function_rows`.
//! Using the same constructor is what makes this a measurement of the map the
//! runtime builds rather than of a second map written to agree with it.
//!
//! The walk is the engine's own: `arm64::decode` over each symbol body, which
//! stops at the first word that is not an instruction. A mask over raw words
//! reads the jump tables and literal pools embedded in `.text` as branches,
//! which is how an earlier version of this file counted 13,553 targets that
//! were not targets. If the decoder is too slow, say so; do not reach for a
//! mask.
//!
//! Kinds: a symbol start; the instruction after a BL or BLR, where the callee
//! returns; a direct B or BL target that leaves its own body; an ifunc slot
//! value, which this does not count and says so rather than leaving out.
//!
//! With a third argument, each address in that file is classified against the
//! map: `body` if a body starts there, `inside-region` if it falls inside a
//! named region that does not start a body there, `outside` otherwise. The
//! middle case is the one that is new information: an FDE start inside a
//! region the map already holds but does not split.

//! # What it measured, and the two filters that decide the numbers
//!
//! The corpus is the five libraries pinned in `scripts/corpus.lock`. Measured
//! on 2026-12-29 against those digests:
//!
//! | library | call or branch target named | return address named |
//! | --- | --- | --- |
//! | `libc.so.6` | 2 of 1,459 | 10 of 2,827 |
//! | `libz.so.1` | 0 of 0 | 40 of 40 |
//! | `libsqlite3.so.0` | 0 of 0 | 2,186 of 2,186 |
//! | `libssl.so.3` | 0 of 0 | 689 of 689 |
//! | `libstdc++.so.6` | 2 of 2 | 6,680 of 6,695 |
//!
//! Every target the map is asked about is unnamed in libc and named in the
//! other four. Two filters bound what those zeros mean, and both make the
//! target count an undercount:
//!
//! * a `bl` target outside every symbol body (a PLT stub in `.plt`) is not
//!   counted at all, so the rows read "targets inside the map", not "call
//!   sites";
//! * a body whose walk reaches a word the decoder refuses ends there, losing
//!   the calls after it: libc 137, libstdc++ 129, libsqlite3 39, libz 3,
//!   libssl 4 bodies.
//!
//! # The row filter this agrees with
//!
//! `scripts/blocker-report.py` builds its rows with `function_symbols`, which
//! keeps `FUNC` symbols only, skips `UND`, `ABS` and zero size, strips the
//! `@version` suffix and deduplicates by name. Skipping the last two gives
//! 2,879 rows for libc where the census counts 2,683; with them the row count
//! is 2,683 and the two agree in all five libraries (2,683 / 88 / 1,408 / 604 /
//! 4,542). A row set built any other way is measuring a different map.
//!
//! # The control that makes a sample mean something
//!
//! Sampling 200 `.eh_frame` starts that no symbol names, and testing the first
//! word for a real entry marker (`paciasp`, `bti`, `stp fp,lr`, `sub sp`),
//! gives 785 of 838. The same test on named symbol starts gives 888 of 888, so
//! the 93.7% is not a loose test; libstdc++'s 180 of 200 is the library to
//! look at first.
//!
//! None of the 5,369 FDE starts that no symbol names falls inside another
//! symbol's declared range, so they are not cold fragments of a named function.

use std::collections::BTreeMap;

use translation_core::arm64::{Arm64Instruction, decode};
use translation_core::guest::code_map::code_map_from_function_rows;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .expect("usage: map_entry_census <library.so> <rows.tsv> [fdes]");
    let rows_path = args
        .next()
        .expect("usage: map_entry_census <library.so> <rows.tsv> [fdes]");
    let fde_path = args.next();

    let bytes = std::fs::read(&path).expect("read the image");
    let mut rows: Vec<(u64, u64, u64)> = Vec::new();
    for line in std::fs::read_to_string(&rows_path)
        .expect("read the rows")
        .lines()
    {
        let mut fields = line.split('\t');
        let (Some(address), Some(offset), Some(size)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if let (Ok(a), Ok(o), Ok(s)) = (address.parse(), offset.parse(), size.parse()) {
            rows.push((a, o, s));
        }
    }

    let map = match code_map_from_function_rows(&rows, &bytes, &[]) {
        Ok(map) => map,
        Err(error) => {
            println!("{path}\tMAP-REFUSED\t{error}");
            return;
        }
    };

    let mut kinds: BTreeMap<&'static str, (usize, usize)> = BTreeMap::new();
    let record =
        |kind: &'static str, named: bool, kinds: &mut BTreeMap<&'static str, (usize, usize)>| {
            let entry = kinds.entry(kind).or_insert((0, 0));
            entry.0 += 1;
            if named {
                entry.1 += 1;
            }
        };

    let mut undecoded = 0usize;
    for (address, offset, size) in &rows {
        let Some(code) = bytes.get(*offset as usize..(*offset + *size) as usize) else {
            continue;
        };
        record("symbol start", map.body_at(*address).is_some(), &mut kinds);
        let body_end = address + (code.len() as u64 / 4) * 4;
        for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
            let here = address + (index as u64) * 4;
            let word = u32::from_le_bytes(*chunk);
            let Ok(instruction) = decode(word, index * 4) else {
                // Not an instruction. The body ends here; anything after this
                // word is data, and reading it as code is the bug this walk
                // exists to avoid.
                undecoded += 1;
                break;
            };
            match instruction {
                Arm64Instruction::BranchLink { displacement } => {
                    let next = here + 4;
                    record("return address", map.body_at(next).is_some(), &mut kinds);
                    if map.body_at(next).is_none() {
                        println!("MISS\treturn address\t{next}");
                    }
                    let target = here.wrapping_add(displacement as u64);
                    if map.contains(target) {
                        record(
                            "call or branch target",
                            map.body_at(target).is_some(),
                            &mut kinds,
                        );
                        if map.body_at(target).is_none() {
                            println!("MISS\tcall or branch target\t{target}");
                        }
                    }
                }
                Arm64Instruction::Branch { displacement } => {
                    let target = here.wrapping_add(displacement as u64);
                    if target >= body_end || target < *address {
                        if target != here && map.contains(target) {
                            record(
                                "call or branch target",
                                map.body_at(target).is_some(),
                                &mut kinds,
                            );
                            if map.body_at(target).is_none() {
                                println!("MISS\tcall or branch target\t{target}");
                            }
                        }
                        // Execution does not continue in this body.
                        break;
                    }
                }
                Arm64Instruction::BranchCondition { displacement, .. }
                | Arm64Instruction::CompareBranch { displacement, .. }
                | Arm64Instruction::TestBitBranch { displacement, .. } => {
                    let target = here.wrapping_add(displacement as u64);
                    if (target >= body_end || target < *address)
                        && target != here
                        && map.contains(target)
                    {
                        record(
                            "call or branch target",
                            map.body_at(target).is_some(),
                            &mut kinds,
                        );
                        if map.body_at(target).is_none() {
                            println!("MISS\tcall or branch target\t{target}");
                        }
                    }
                }
                Arm64Instruction::Return => break,
                _ => {}
            }
        }
    }

    let (mut total, mut named) = (0usize, 0usize);
    for (kind, (all, bodies)) in &kinds {
        println!("{path}\t{kind}\t{bodies}\t{all}");
        total += all;
        named += bodies;
    }
    println!("{path}\tTOTAL\t{named}\t{total}\trows={}", rows.len());
    println!("{path}\tUNDECODED-BODIES\t{undecoded}");

    if let Some(fde_path) = fde_path {
        let mut classes: BTreeMap<&'static str, usize> = BTreeMap::new();
        let mut seen: Vec<u64> = Vec::new();
        for line in std::fs::read_to_string(&fde_path)
            .expect("read the fdes")
            .lines()
        {
            let Some(text) = line.split_whitespace().next() else {
                continue;
            };
            let Ok(start) = u64::from_str_radix(text.trim_start_matches("0x"), 16) else {
                continue;
            };
            seen.push(start);
            let class = if map.body_at(start).is_some() {
                "body"
            } else if map.region_of(start).is_some() {
                "inside-region"
            } else {
                "outside"
            };
            *classes.entry(class).or_insert(0) += 1;
        }
        for (class, count) in &classes {
            println!("{path}\tFDE-{class}\t{count}");
        }
        println!("{path}\tFDE-total\t{}", seen.len());
    }
}
