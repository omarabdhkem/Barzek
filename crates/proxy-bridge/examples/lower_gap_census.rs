//! Count the words in a corpus that decode and are not lowered.
//!
//! The question this answers is narrow and worth keeping narrow: not "how much
//! of libc lowers" - `real_coverage` answers that - but "is there any word the
//! decoder accepts and the lowering refuses". A word in that gap is the failure
//! the two-layer refusal was built to make visible: the decoder says it knows
//! the instruction and the lowering says it cannot emit it, and the symptom is a
//! `NotLowered` refusal that reads exactly like a feature nobody wrote.
//!
//! Each distinct word is offered to the translator as a two-word body, itself
//! followed by `RET`, which is the same shape the registry guard in
//! `runtime.rs` uses. A word counts as lowering when that body translates.
//!
//! Usage: lower_gap_census <manifest>... [--commit <sha>]
//!
//! The manifest is the one `scripts/blocker-report.py` writes: a header naming
//! the library and its image, then one `function` line per function with its
//! name, address, and size.

use std::collections::BTreeMap;

use translation_core::arm64::{self, Arm64Instruction};
use translation_core::{CodeMap, TranslationError, TranslationRuntime};

const RET: u32 = 0xd65f_03c0;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let mut commit = String::from("(no commit given)");
    let mut manifests = Vec::new();
    let mut index = 0;
    while index < arguments.len() {
        if arguments[index] == "--commit" {
            commit = arguments[index + 1].clone();
            index += 2;
        } else {
            manifests.push(arguments[index].clone());
            index += 1;
        }
    }
    if manifests.is_empty() {
        eprintln!("usage: lower_gap_census <manifest>... [--commit <sha>]");
        std::process::exit(2);
    }

    // Occurrence-weighted, because a word that appears once in the corpus and a
    // word that appears in every function are different findings.
    let mut occurrences: BTreeMap<u32, u64> = BTreeMap::new();
    let mut functions = 0u64;

    for manifest in &manifests {
        let text = std::fs::read_to_string(manifest).expect("the manifest reads");
        let mut image_path = None;
        let mut library = String::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.first().copied() {
                Some("library") => library = fields[1].to_string(),
                Some("image") => image_path = Some(fields[1].to_string()),
                Some("function") if fields.len() >= 5 => {
                    let address = u64::from_str_radix(fields[2].trim_start_matches("0x"), 16)
                        .expect("the address parses");
                    let size: u64 = fields[4].parse().expect("the size parses");
                    let path = image_path
                        .as_ref()
                        .expect("an image line precedes the functions");
                    let bytes = std::fs::read(path).expect("the image reads");
                    let start = (address as usize).min(bytes.len());
                    let end = (start + size as usize).min(bytes.len());
                    let mut at = start;
                    while at + 4 <= end {
                        let word = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
                        *occurrences.entry(word).or_insert(0) += 1;
                        at += 4;
                    }
                    functions += 1;
                }
                _ => {}
            }
        }
        eprintln!("{manifest}: {library}");
    }

    let distinct = occurrences.len();
    let mut decoded = 0u64;
    let mut lowered = 0u64;
    let mut gap: Vec<(u32, Arm64Instruction, u64)> = Vec::new();
    let mut decoder_refusals = 0u64;
    let mut other: BTreeMap<String, u64> = BTreeMap::new();

    for (word, count) in &occurrences {
        match arm64::decode(*word, 0) {
            Err(_) => decoder_refusals += 1,
            Ok(instruction) => {
                decoded += 1;
                let mut map = CodeMap::new();
                let body: Vec<u8> = [*word, RET]
                    .iter()
                    .flat_map(|word| word.to_le_bytes())
                    .collect();
                map.insert(0x1000, body).expect("the two-word body maps");
                let runtime = TranslationRuntime::new(map);
                match runtime.translates(0x1000) {
                    Ok(_) => lowered += 1,
                    // A branch whose target leaves the two-word body is not a
                    // lowering gap: the instruction is understood and the
                    // translator would emit it inside a body that contains the
                    // target. Only `NotLowered` is the gap this counts.
                    Err(TranslationError::NotLowered { .. }) => {
                        gap.push((*word, instruction, *count))
                    }
                    Err(error) => {
                        let kind = match error {
                            TranslationError::UnsupportedInstruction { .. } => "decoder refuses",
                            TranslationError::InvalidBranchTarget { .. } => {
                                "branch target outside the two-word body"
                            }
                            TranslationError::NotLowered { .. } => "not lowered",
                            _ => "other",
                        };
                        *other.entry(kind.to_string()).or_insert(0) += 1;
                    }
                }
            }
        }
    }

    let total_occurrences: u64 = occurrences.values().sum();
    let gap_occurrences: u64 = gap.iter().map(|(_, _, count)| count).sum();
    gap.sort_by_key(|entry| std::cmp::Reverse(entry.2));

    println!(
        "commit {commit}: {functions} functions, {total_occurrences} words, {distinct} distinct"
    );
    println!(
        "  decoder refuses {decoder_refusals} distinct; {decoded} decode; {lowered} of those lower"
    );
    println!(
        "  decode but do not lower: {} distinct, {gap_occurrences} of {total_occurrences} words ({:.4}%)",
        gap.len(),
        if total_occurrences == 0 {
            0.0
        } else {
            100.0 * gap_occurrences as f64 / total_occurrences as f64
        }
    );
    for (reason, count) in &other {
        println!("  not a lowering gap: {count} distinct words refused for \"{reason}\"");
    }
    for (word, instruction, count) in gap.iter().take(30) {
        println!("    {word:#010x} x{count}: {instruction:?}");
    }
}
