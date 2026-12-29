//! Probe named addresses in a library: does each one decode, lower, translate?
//!
//! Usage: fde_entry_probe <library.so> <fde-ranges.tsv> <text-addr> <text-offset> <addr>...
//!
//! Addresses are hex. Each is treated as an entry: its body runs to the end of
//! the FDE range that starts there, so an address with no FDE is reported as
//! such rather than guessed at. Answers the same three questions
//! `fde_entry_coverage` asks of the whole set, for a handful of addresses a
//! milestone names.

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
    for spec in &args[4..] {
        let address = u64::from_str_radix(spec.trim_start_matches("0x"), 16).expect("address");
        let Some((start, end)) = ranges.iter().find(|(s, _)| *s == address).copied() else {
            println!("{spec}\tno FDE starts here");
            continue;
        };
        let (Some(from), Some(to)) = (to_offset(start), to_offset(end)) else {
            println!("{spec}\toutside .text");
            continue;
        };
        let code = bytes[from..to].to_vec();

        let mut decodes = true;
        let mut terminated = false;
        for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
            let word = u32::from_le_bytes(*chunk);
            let Ok(instruction) = decode(word, index * 4) else {
                decodes = false;
                println!(
                    "{spec}\tfirst refused word at +{:#x}: {word:#010x}",
                    (index as u64) * 4
                );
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

        let alone = backend.translate(&TranslationRequest {
            code: &code,
            guest_address: start,
        });
        let lowers = matches!(
            alone,
            Ok(_) | Err(TranslationError::InvalidBranchTarget { .. })
        );

        // Callees: every FDE body a direct bl reaches.
        let mut callees: Vec<Vec<u8>> = Vec::new();
        let mut addresses: Vec<u64> = Vec::new();
        let mut missing: Vec<u64> = Vec::new();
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
            match ranges.iter().find(|(s, _)| *s == target).copied() {
                Some((cs, ce)) => match (to_offset(cs), to_offset(ce)) {
                    (Some(a), Some(b)) => {
                        addresses.push(target);
                        callees.push(bytes[a..b].to_vec());
                    }
                    _ => missing.push(target),
                },
                None => missing.push(target),
            }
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

        println!(
            "{spec}\tlen={}\tdecodes={decodes}\tterminated={terminated}\tlowers={lowers}\tcallees={}\tcallees_without_fde={missing:?}\ttranslates_unit={}",
            code.len(),
            addresses.len(),
            unit.is_ok()
        );
    }
}
