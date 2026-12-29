//! Which exported functions can be a demonstration specimen?
//!
//! Usage: entry_candidates <library.so> <fde-ranges.tsv> <text-addr> <text-offset> <names.tsv>
//!
//! A specimen has to decode, lower on its own, translate as a unit with its
//! callees, and call at least one other function - the last so that the
//! dispatch this milestone is about is actually exercised. Prints one line per
//! function that passes all four, and a total for each stage.

use translation_core::arm64::{Arm64Instruction, decode};
use translation_core::{
    TranslationBackend, TranslationError, TranslationRequest, TranslationUnit, TranslatorBackend,
    UnitBody,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = &args[0];
    let text_addr = u64::from_str_radix(args[2].trim_start_matches("0x"), 16).expect("text addr");
    let text_off = u64::from_str_radix(args[3].trim_start_matches("0x"), 16).expect("text off");

    let bytes = std::fs::read(path).expect("read the image");
    let to_offset = |address: u64| -> Option<usize> {
        let delta = address.checked_sub(text_addr)?;
        usize::try_from(text_off.checked_add(delta)?).ok()
    };

    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for line in std::fs::read_to_string(&args[1])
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

    let backend = TranslatorBackend::new();
    let names = std::fs::read_to_string(&args[4]).expect("read the names");
    let (mut examined, mut decodable, mut lowering, mut passing) = (0usize, 0usize, 0usize, 0usize);
    for line in names.lines() {
        let Some((addr_text, name)) = line.split_once('\t') else {
            continue;
        };
        let Ok(address) = u64::from_str_radix(addr_text, 16) else {
            continue;
        };
        examined += 1;
        let Some((start, end)) = ranges.iter().find(|(s, _)| *s == address).copied() else {
            continue;
        };
        let (Some(from), Some(to)) = (to_offset(start), to_offset(end)) else {
            continue;
        };
        let code = bytes[from..to].to_vec();

        let mut decodes = true;
        let mut terminated = false;
        for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
            let Ok(instruction) = decode(u32::from_le_bytes(*chunk), index * 4) else {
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
        if !decodes || !terminated {
            continue;
        }
        decodable += 1;

        let alone = backend.translate(&TranslationRequest {
            code: &code,
            guest_address: start,
        });
        if !matches!(
            alone,
            Ok(_) | Err(TranslationError::InvalidBranchTarget { .. })
        ) {
            continue;
        }
        lowering += 1;

        let mut callees: Vec<Vec<u8>> = Vec::new();
        let mut addresses: Vec<u64> = Vec::new();
        for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
            let Ok(Arm64Instruction::BranchLink { displacement }) =
                decode(u32::from_le_bytes(*chunk), index * 4)
            else {
                continue;
            };
            let target = start + (index as u64) * 4 + (displacement as u64);
            if target == start || addresses.contains(&target) {
                continue;
            }
            if let Some((cs, ce)) = ranges.iter().find(|(s, _)| *s == target).copied()
                && let (Some(a), Some(b)) = (to_offset(cs), to_offset(ce))
            {
                addresses.push(target);
                callees.push(bytes[a..b].to_vec());
            }
        }
        if callees.is_empty() {
            continue;
        }
        let mut bodies: Vec<UnitBody<'_>> = vec![UnitBody {
            address: start,
            code: &code,
        }];
        for (address, callee) in addresses.iter().zip(callees.iter()) {
            bodies.push(UnitBody {
                address: *address,
                code: callee,
            });
        }
        let unit = backend
            .translate_unit_with_options(&TranslationUnit::new(&bodies, start), Default::default());
        if unit.is_ok() {
            passing += 1;
            println!(
                "CANDIDATE\t{name}\t{address:#x}\tcallees={}",
                addresses.len()
            );
        }
    }
    println!(
        "TOTAL\texamined={examined}\tdecode_and_terminate={decodable}\tlower={lowering}\tcandidates={passing}"
    );
}
