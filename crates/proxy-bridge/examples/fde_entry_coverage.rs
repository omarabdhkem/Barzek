//! Of the addresses `.eh_frame` names that no symbol does, how many decode,
//! how many lower, and how many translate?
//!
//! Usage: fde_entry_coverage <library.so> <fde-ranges.tsv> <text-addr> <text-offset>
//!
//! The ranges are `start..end` in hex from `readelf --debug-dump=frames`, one
//! per FDE. `<text-addr>` and `<text-offset>` come from the section header for
//! `.text`, and are how a guest address becomes a file offset here.
//!
//! Three questions, asked in order, because they can fail independently:
//!
//! * **decodes**: every word from the start to the end of the FDE decodes, and
//!   the walk reaches a `ret` or a `b` that leaves. A body that runs into a
//!   word the decoder refuses, or off the end without a terminator, is not a
//!   body this engine can hold.
//! * **lowers**: the translator accepts the body on its own, with no callees.
//! * **translates**: the translator accepts a unit of the body plus the body of
//!   every direct `bl` target that is itself one of these FDE ranges or a
//!   symbol body, one level deep. This is the offer `real_coverage` makes.
//!
//! Nothing is added to the map here. The question is whether these addresses
//! are usable entries, not whether a map can be made to hold them.

use std::collections::BTreeMap;

use translation_core::Options;
use translation_core::arm64::{Arm64Instruction, decode};
use translation_core::{
    TranslationBackend, TranslationError, TranslationRequest, TranslationUnit, TranslatorBackend,
    UnitBody,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = &args[0];
    let ranges_path = &args[1];
    let text_addr = u64::from_str_radix(args[2].trim_start_matches("0x"), 16).expect("text addr");
    let text_off = u64::from_str_radix(args[3].trim_start_matches("0x"), 16).expect("text off");
    // Fifth argument: the symbol rows. Addresses that start a symbol are not
    // FDE-only and are skipped, so the counts describe the new starts alone.
    let symbols: std::collections::BTreeSet<u64> = match args.get(4) {
        Some(rows_path) => std::fs::read_to_string(rows_path)
            .expect("read the rows")
            .lines()
            .filter_map(|line| line.split('\t').next()?.parse().ok())
            .collect(),
        None => Default::default(),
    };

    let bytes = std::fs::read(path).expect("read the image");
    let to_offset = |address: u64| -> Option<usize> {
        let delta = address.checked_sub(text_addr)?;
        usize::try_from(text_off.checked_add(delta)?).ok()
    };

    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for line in std::fs::read_to_string(ranges_path)
        .expect("read the ranges")
        .lines()
    {
        let Some((start, end)) = line.trim().split_once("..") else {
            continue;
        };
        if let (Ok(s), Ok(e)) = (u64::from_str_radix(start, 16), u64::from_str_radix(end, 16)) {
            ranges.push((s, e));
        }
    }

    let body_of = |start: u64, end: u64| -> Option<Vec<u8>> {
        let from = to_offset(start)?;
        let to = to_offset(end)?;
        bytes.get(from..to).map(<[u8]>::to_vec)
    };

    let backend = TranslatorBackend::new();
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let bump = |key: &'static str, counts: &mut BTreeMap<&'static str, usize>| {
        *counts.entry(key).or_insert(0) += 1;
    };

    for (start, end) in &ranges {
        let (start, end) = (*start, *end);
        if symbols.contains(&start) {
            continue;
        }
        let Some(code) = body_of(start, end) else {
            bump("no bytes", &mut counts);
            continue;
        };
        if code.len() < 4 || code.len() % 4 != 0 {
            bump("not word aligned", &mut counts);
            continue;
        }

        // 1. Does it decode, and does the walk end properly?
        let mut decodes = true;
        let mut terminated = false;
        for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
            let word = u32::from_le_bytes(*chunk);
            let Ok(instruction) = decode(word, index * 4) else {
                decodes = false;
                break;
            };
            match instruction {
                Arm64Instruction::Return => {
                    terminated = true;
                    break;
                }
                Arm64Instruction::Branch { displacement } => {
                    let here = start + (index as u64) * 4;
                    let target = here.wrapping_add(displacement as u64);
                    if target < start || target >= end {
                        terminated = true;
                        break;
                    }
                }
                _ => {}
            }
        }
        if !decodes {
            bump("decoder refuses a word", &mut counts);
            continue;
        }
        if !terminated {
            bump("decodes, no terminator", &mut counts);
            continue;
        }
        bump("decodes", &mut counts);

        // 2. Does it lower on its own?
        let mut alone_ok = false;
        let alone = backend.translate(&TranslationRequest {
            code: &code,
            guest_address: start,
        });
        match &alone {
            Ok(_) | Err(TranslationError::InvalidBranchTarget { .. }) => {
                bump("lowers", &mut counts);
                alone_ok = true;
            }
            Err(_) => {}
        }

        // 3. Does a unit of it plus its callees translate?
        let mut callees: Vec<Vec<u8>> = Vec::new();
        let mut callee_addresses: Vec<u64> = Vec::new();
        for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
            let Ok(Arm64Instruction::BranchLink { displacement }) =
                decode(u32::from_le_bytes(*chunk), index * 4)
            else {
                continue;
            };
            let here = start + (index as u64) * 4;
            let target = here.wrapping_add(displacement as u64);
            if target == start || callee_addresses.contains(&target) {
                continue;
            }
            // A callee body is the FDE range that starts at the target, which
            // is the only body boundary this file knows about.
            if let Some((callee_start, callee_end)) =
                ranges.iter().find(|(s, _)| *s == target).copied()
                && let Some(callee) = body_of(callee_start, callee_end)
            {
                callee_addresses.push(target);
                callees.push(callee);
            }
        }
        let with_callees = !callees.is_empty();
        let mut bodies: Vec<UnitBody<'_>> = vec![UnitBody {
            address: start,
            code: &code,
        }];
        for (address, callee) in callee_addresses.iter().zip(callees.iter()) {
            bodies.push(UnitBody {
                address: *address,
                code: callee,
            });
        }
        let unit = backend
            .translate_unit_with_options(&TranslationUnit::new(&bodies, start), Options::default());
        if unit.is_ok() {
            bump("translates", &mut counts);
            if with_callees {
                bump("translates with callees", &mut counts);
            }
        }
        match (alone_ok, unit.is_ok()) {
            (true, true) => bump("lowers and its FDE callees translate", &mut counts),
            (true, false) => bump("lowers, FDE callees do not translate", &mut counts),
            (false, true) => bump("lowers only with its FDE callees", &mut counts),
            (false, false) => {}
        }
    }

    for (key, value) in &counts {
        println!("{path}\t{key}\t{value}");
    }
    println!("{path}\tFDE-total\t{}", ranges.len());
}
