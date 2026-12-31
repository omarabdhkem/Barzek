//! Every word this engine refuses in an AArch64 ELF64, with its address.
//!
//!     cargo run -p translation-core --release --example refused_words -- <file>
//!
//! This is the metric, not a proxy: the question "how far does a real program
//! get" is answered by "which words does the translator refuse", and a count
//! scoped to one instruction class can read zero while the program is still
//! blocked on a word outside that class. The class breakdown is printed as a
//! section for orientation; it is not the definition.
//!
//! A word counts as refused when the decoder or the translator refuses it, and
//! any other failure aborts the run, because a different defect hiding as a
//! refusal would understate what is missing.
use std::collections::BTreeMap;
use std::time::Instant;

use translation_core::arm64::{Arm64Instruction, VectorOperation, decode};
use translation_core::{TranslationBackend, TranslationRequest, TranslatorBackend};

/// Refuse to measure with a binary older than the sources it was built from.
///
/// Cargo decides freshness from mtimes, and an edit that lands in the same
/// second as a build can look older than the build: the old binary is then
/// reused and the run prints the previous edit's answer. Cleaning does not
/// always clear it - the library rlib can be the stale artifact, in which case
/// deleting the example only relinks the old code - so the binary checks itself
/// against every source file beside it, and a tie counts as stale.
fn assert_not_stale() {
    use std::time::SystemTime;

    fn newest_source(directory: &std::path::Path, newest: &mut (SystemTime, String)) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "target" {
                    newest_source(&path, newest);
                }
            } else if (name.ends_with(".rs") || name == "Cargo.toml")
                && let Ok(stamp) = entry.metadata().and_then(|m| m.modified())
                && stamp > newest.0
            {
                *newest = (stamp, path.display().to_string());
            }
        }
    }

    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut newest = (SystemTime::UNIX_EPOCH, String::new());
    newest_source(manifest, &mut newest);
    let binary = std::env::current_exe().expect("current executable");
    let built = std::fs::metadata(&binary)
        .and_then(|m| m.modified())
        .expect("the binary's mtime");
    assert!(
        built > newest.0,
        "STALE ARTIFACT: {} was built before {}, so this run would measure the previous source. Rebuild with a distinct mtime.",
        binary.display(),
        newest.1
    );
}

fn le(d: &[u8], off: usize, n: usize) -> Option<u64> {
    let b = d.get(off..off.checked_add(n)?)?;
    Some(b.iter().rev().fold(0, |v, &x| (v << 8) | u64::from(x)))
}

/// Every word in a section carrying SHF_EXECINSTR, with the address it lives at.
fn executable_words(d: &[u8]) -> Vec<(u64, u32)> {
    assert_eq!(
        d.get(..6),
        Some(&b"\x7fELF\x02\x01"[..]),
        "ELF64 little-endian"
    );
    assert_eq!(le(d, 18, 2), Some(183), "AArch64");
    let shoff = usize::try_from(le(d, 0x28, 8).expect("section header offset")).expect("fits");
    let entsize = le(d, 0x3a, 2).expect("section header size") as usize;
    let count = le(d, 0x3c, 2).expect("section count") as usize;
    let mut words = Vec::new();
    for index in 0..count {
        let sh = shoff + index * entsize;
        if le(d, sh + 8, 8).expect("flags") & 4 == 0 || le(d, sh + 4, 4) == Some(8) {
            continue;
        }
        let file_offset = usize::try_from(le(d, sh + 24, 8).expect("offset")).expect("fits");
        let size = usize::try_from(le(d, sh + 32, 8).expect("size")).expect("fits");
        let address = le(d, sh + 16, 8).expect("address");
        for (index, word) in d[file_offset..file_offset + size]
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
        {
            let word = u32::from_le_bytes(*word);
            // Zero words are padding or data tables inside an executable
            // section, not encodable instructions.
            if word != 0 {
                words.push((address + (index as u64) * 4, word));
            }
        }
    }
    words
}

/// `None` when the word translates, `Some(reason)` when it is refused.
///
/// Translation only, never execution: asking whether a word translates is the
/// question, and running it would fault on any instruction that touches memory
/// the harness has not mapped - `ldp x29, x30, [sp], #16` faults at once, and
/// that is the harness, not the engine.
fn refusal(word: u32) -> Option<String> {
    let mut body = word.to_le_bytes().to_vec();
    body.extend_from_slice(&0xd65f_03c0u32.to_le_bytes()); // ret
    let request = TranslationRequest {
        code: &body,
        guest_address: 0x1000,
    };
    match TranslatorBackend::new().translate(&request) {
        Ok(_) => None,
        Err(error) => Some(format!("{error}")),
    }
}

fn sha256(path: &str) -> String {
    let out = std::process::Command::new("sha256sum")
        .arg(path)
        .output()
        .expect("sha256sum");
    String::from_utf8(out.stdout)
        .expect("utf-8")
        .split_whitespace()
        .next()
        .unwrap_or("unknown")
        .to_owned()
}

/// Three-same: bits 28:24 are 01110, bit 21 set, bit 10 set. Used only for the
/// breakdown; the count that matters above does not depend on it.
fn is_three_same(word: u32) -> bool {
    (word >> 24) & 0x1f == 0x0e && (word >> 21) & 1 == 1 && (word >> 10) & 1 == 1
}

fn main() {
    assert_not_stale();
    let path = std::env::args()
        .nth(1)
        .expect("usage: refused_words <file>");
    let bytes = std::fs::read(&path).expect("read the file");
    let words = executable_words(&bytes);
    let started = Instant::now();

    let mut refused: Vec<(u64, u32, String)> = Vec::new();
    let mut undecodable = 0u32;
    let mut by_class: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    let (mut three_same, mut three_same_refused) = (0u32, 0u32);
    let mut branches = 0u32;
    for (address, word) in &words {
        let decoded = decode(*word, 0);
        if let Ok(instruction) = &decoded {
            // A branch is refused by this harness, not by the translator: the
            // one-word body has no target to reach. Counting that as a refusal
            // would blame the engine for the measurement.
            if matches!(
                instruction,
                Arm64Instruction::Branch { .. }
                    | Arm64Instruction::BranchCondition { .. }
                    | Arm64Instruction::CompareBranch { .. }
                    | Arm64Instruction::CompareBranch32 { .. }
                    | Arm64Instruction::BranchLink { .. }
                    | Arm64Instruction::BranchRegister { .. }
                    | Arm64Instruction::BranchLinkRegister { .. }
            ) {
                branches += 1;
                continue;
            }
        }
        if decoded.is_err() {
            undecodable += 1;
        }
        let entry = by_class.entry((*word >> 21) & 0x7ff).or_insert((0, 0));
        entry.1 += 1;
        let class_three_same = is_three_same(*word);
        if class_three_same {
            three_same += 1;
        }
        if let Some(reason) = refusal(*word) {
            // A branch with no body in this one-word unit is refused by the
            // harness, not by the translator: counting it would blame the engine
            // for the measurement.
            if reason.contains("no body for") {
                branches += 1;
                continue;
            }
            assert!(
                reason.to_lowercase().contains("unsupported"),
                "{word:#010x} at {address:#x} failed for a reason that is not a refusal: {reason}"
            );
            entry.0 += 1;
            if class_three_same {
                three_same_refused += 1;
            }
            refused.push((*address, *word, reason));
        }
    }

    let elapsed = started.elapsed();
    println!("file {path}");
    println!("sha256 {}", sha256(&path));
    println!("executable words {}", words.len());
    println!(
        "REFUSED {} of {} words ({:.2}%), {} of them undecodable, {} branches not tested, measured in {:.1} ms",
        refused.len(),
        words.len(),
        refused.len() as f64 * 100.0 / words.len() as f64,
        undecodable,
        branches,
        elapsed.as_secs_f64() * 1000.0
    );

    println!("\nby class (top 11 bits of the word; refused, seen):");
    let mut classes: Vec<_> = by_class
        .iter()
        .filter(|(_, (bad, _))| *bad > 0)
        .map(|(class, (bad, seen))| (*class, *bad, *seen))
        .collect();
    classes.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    for (class, bad, seen) in classes.iter().take(20) {
        println!(
            "  {class:>4}  {bad:>5} of {seen:>6}  ({:.0}% of the class)",
            100.0 * f64::from(*bad) / f64::from(*seen)
        );
    }
    println!("  {} classes refuse something", classes.len());

    println!("\nthree-same section: {three_same} words in the class, {three_same_refused} refused");
    let _ = VectorOperation::And;
    let _: Option<Arm64Instruction> = None;

    println!("\nfirst 40 refused words:");
    for (address, word, reason) in refused.iter().take(40) {
        println!("  {address:#010x}  {word:#010x}  {reason}");
    }
}
