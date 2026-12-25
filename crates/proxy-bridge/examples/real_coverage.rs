//! Measure how much real, compiler-produced AArch64 the translator lowers.
//!
//! Run against a real shared object and a list of its function names:
//!
//! ```text
//! cargo run --release -p proxy-bridge --example real_coverage -- libc.so.6 names.txt
//! ```
//!
//! It reports two numbers and a ranked list of what blocked the rest:
//!
//! * function share: functions the translator lowers end to end,
//! * instruction share: distinct instruction words it lowers, weighted by how
//!   often they appear in the corpus,
//! * blockers: the first instruction that stopped a function, by cause, ranked
//!   by how many functions it blocked.
//!
//! The corpus this was first run against, so the numbers can be reproduced:
//!
//! * Debian trixie `libc6_2.41-12+deb13u6_arm64.deb` from
//!   `deb.debian.org/debian/pool/main/g/glibc/`, extracted with `dpkg-deb -x`;
//! * the function list is `readelf -sW <libc.so.6>` filtered to
//!   `$4 == "FUNC" && $3 > 0 && $7 != "UND"`, names stripped at `@`, sorted and
//!   deduplicated with `sort -u`.
//!
//! Nothing here changes the engine; it only asks it questions.

use std::collections::BTreeMap;
use std::path::Path;

use proxy_bridge::elf::LoadedLibrary;
use translation_core::arm64::{self, Arm64Instruction};
use translation_core::{
    TranslationBackend, TranslationError, TranslationRequest, TranslatorBackend,
};

fn variant_name(instruction: &Arm64Instruction) -> String {
    let text = format!("{instruction:?}");
    text.split([' ', '{']).next().unwrap_or("?").to_owned()
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    if arguments.len() < 3 {
        eprintln!("usage: real_coverage <shared-object> <function-names-file>");
        std::process::exit(2);
    }
    let library = match LoadedLibrary::load(Path::new(&arguments[1])) {
        Ok(library) => library,
        Err(error) => {
            eprintln!("cannot load {}: {error}", arguments[1]);
            std::process::exit(1);
        }
    };
    let names = std::fs::read_to_string(&arguments[2]).expect("function name list");
    let backend = TranslatorBackend::new();

    let mut functions_total = 0usize;
    let mut functions_lowered = 0usize;
    let mut instructions_in_lowered = 0usize;
    let mut instructions_total = 0usize;
    let mut blockers: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut word_counts: BTreeMap<u32, usize> = BTreeMap::new();

    for name in names.lines() {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let Ok(symbol) = library.symbol(name) else {
            continue;
        };
        let Ok(code) = library.code_for(&symbol) else {
            continue;
        };
        if code.len() < 4 || !code.len().is_multiple_of(4) {
            continue;
        }
        functions_total += 1;
        let words = code.len() / 4;
        instructions_total += words;
        for chunk in code.as_chunks::<4>().0 {
            *word_counts.entry(u32::from_le_bytes(*chunk)).or_default() += 1;
        }
        match backend.translate(&TranslationRequest {
            code,
            guest_address: symbol.address,
        }) {
            Ok(_) => {
                functions_lowered += 1;
                instructions_in_lowered += words;
            }
            Err(TranslationError::UnsupportedInstruction { word, offset }) => {
                let reason = match arm64::decode(word, offset) {
                    Ok(instruction) => format!("translator refuses {}", variant_name(&instruction)),
                    Err(error) => format!("decoder refuses: {error}"),
                };
                let entry = blockers
                    .entry(reason)
                    .or_insert_with(|| (0, format!("{name}+0x{offset:x}")));
                entry.0 += 1;
            }
            Err(other) => {
                let entry = blockers
                    .entry(format!("other: {other}"))
                    .or_insert_with(|| (0, name.to_owned()));
                entry.0 += 1;
            }
        }
    }

    // Instruction share, weighted by how often each distinct word appears. A
    // word is judged in a two-instruction body so the translator's own decode
    // and supported-set decide; a branch whose target falls outside that body
    // is a target error, not an unsupported instruction, so it counts as
    // supported.
    let mut words_lowered = 0usize;
    let mut words_total = 0usize;
    let mut word_blockers: BTreeMap<String, usize> = BTreeMap::new();
    for (word, count) in &word_counts {
        words_total += count;
        let body: Vec<u8> = word
            .to_le_bytes()
            .into_iter()
            .chain(0xd65f_03c0u32.to_le_bytes())
            .collect();
        let supported = match backend.translate(&TranslationRequest {
            code: &body,
            guest_address: 0,
        }) {
            Ok(_) => true,
            Err(TranslationError::UnsupportedInstruction { word, offset }) => {
                let reason = match arm64::decode(word, offset) {
                    Ok(instruction) => format!("translator refuses {}", variant_name(&instruction)),
                    Err(error) => format!("decoder refuses: {error}"),
                };
                *word_blockers.entry(reason).or_default() += count;
                false
            }
            Err(_) => true,
        };
        if supported {
            words_lowered += count;
        }
    }

    println!(
        "functions: {functions_lowered} of {functions_total} lower end to end ({:.1}%)",
        percent(functions_lowered, functions_total)
    );
    println!(
        "instructions in those functions: {instructions_in_lowered} of {instructions_total} ({:.1}%)",
        percent(instructions_in_lowered, instructions_total)
    );
    println!(
        "distinct words: {} of {} lower, weighted by occurrence: {words_lowered} of {words_total} ({:.1}%)",
        word_counts
            .keys()
            .filter(|word| {
                let body: Vec<u8> = word
                    .to_le_bytes()
                    .into_iter()
                    .chain(0xd65f_03c0u32.to_le_bytes())
                    .collect();
                matches!(
                    backend.translate(&TranslationRequest {
                        code: &body,
                        guest_address: 0
                    }),
                    Ok(_) | Err(TranslationError::InvalidBranchTarget { .. })
                )
            })
            .count(),
        word_counts.len(),
        percent(words_lowered, words_total)
    );

    let mut families: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (reason, (count, _)) in &blockers {
        if let Some(rest) = reason.strip_prefix("decoder refuses: unsupported ARM64 instruction 0x")
            && let Some(hex) = rest.split(' ').next()
            && let Ok(word) = u32::from_str_radix(hex, 16)
        {
            *families.entry(family(word)).or_default() += count;
        } else if reason.starts_with("other:") {
            *families
                .entry("branch target outside the function body")
                .or_default() += count;
        }
    }
    let mut ranked_families: Vec<(&str, usize)> = families.into_iter().collect();
    ranked_families.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    println!("\nfunctions blocked, by encoding family:");
    for (name, count) in ranked_families.iter().take(12) {
        println!("{count:5}  {name}");
    }

    let mut word_families: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (reason, count) in &word_blockers {
        if let Some(rest) = reason.strip_prefix("decoder refuses: unsupported ARM64 instruction 0x")
            && let Some(hex) = rest.split(' ').next()
            && let Ok(word) = u32::from_str_radix(hex, 16)
        {
            *word_families.entry(family(word)).or_default() += count;
        }
    }
    let mut ranked_word_families: Vec<(&str, usize)> = word_families.into_iter().collect();
    ranked_word_families.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    println!("\ninstruction occurrences not lowered, by encoding family:");
    for (name, count) in ranked_word_families.iter().take(12) {
        println!("{count:5}  {name}");
    }

    let mut ranked: Vec<(String, (usize, String))> = blockers.into_iter().collect();
    ranked.sort_by_key(|entry| std::cmp::Reverse(entry.1.0));
    println!("\nwhat stopped a function first (functions, cause, example):");
    for (reason, (count, example)) in ranked.iter().take(20) {
        println!("{count:5}  {reason}  [{example}]");
    }

    let mut ranked_words: Vec<(String, usize)> = word_blockers.into_iter().collect();
    ranked_words.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    println!("\ninstruction occurrences not lowered (occurrences, cause):");
    for (reason, count) in ranked_words.iter().take(20) {
        println!("{count:5}  {reason}");
    }
}

/// Group a refused word by the encoding family it belongs to.
///
/// The decoder refuses these, so the classification is by the top-level opcode
/// fields of the A64 encoding rather than by a decoded instruction. It is a
/// coarse bucket on purpose: the question is which handful of families carry
/// the missing share, not which exact mnemonic each word is.
fn family(word: u32) -> &'static str {
    if word == 0xd400_0001 {
        return "SVC (system call)";
    }
    if word & 0xffff_fc1f == 0xd63f_0000 || word & 0xffff_fc1f == 0xd61f_0000 {
        return "indirect branch or call (BR/BLR)";
    }
    match (word >> 25) & 0b111 {
        // Data processing, immediate.
        0b100 => match (word >> 23) & 0b111 {
            0b010 | 0b011 => "add/subtract immediate",
            0b100 => "logical immediate",
            0b101 => "move wide immediate",
            0b110 => "bitfield",
            0b111 => "extract",
            _ => "data processing immediate, other",
        },
        // Branches, exception, system.
        0b101 => "branch, exception or system",
        // Loads and stores.
        0b001 | 0b011 => "load/store",
        // Data processing, register.
        0b010 => "data processing register",
        // SIMD and floating point.
        0b110 | 0b111 => "SIMD and floating point",
        _ => "other",
    }
}

fn percent(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        100.0 * part as f64 / whole as f64
    }
}
