//! Count the Advanced SIMD three-same words in an AArch64 ELF64 and how many
//! of them this engine still refuses.
//!
//!     cargo run -p translation-core --example three_same_census -- <file>
//!
//! The count exists so a refusal number is reproducible: it names the file and
//! its sha256, it walks only executable sections, and it decides each word by
//! asking the decoder and then the translator rather than by reading a table.
//! A number quoted anywhere else is a model output; a number from here is a
//! measurement.
use std::collections::BTreeMap;

use translation_core::arm64::{Arm64Instruction, decode};
use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, TranslationRuntime,
};

fn le(d: &[u8], off: usize, n: usize) -> Option<u64> {
    let b = d.get(off..off.checked_add(n)?)?;
    Some(b.iter().rev().fold(0, |v, &x| (v << 8) | u64::from(x)))
}

/// Every word in a section carrying SHF_EXECINSTR, skipping SHT_NOBITS.
fn executable_words(d: &[u8]) -> Vec<u32> {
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
        let start = usize::try_from(le(d, sh + 24, 8).expect("offset")).expect("fits");
        let size = usize::try_from(le(d, sh + 32, 8).expect("size")).expect("fits");
        for word in d[start..start + size].as_chunks::<4>().0 {
            let word = u32::from_le_bytes(*word);
            // Zero words are padding or data tables inside an executable
            // section, not encodable instructions.
            if word != 0 {
                words.push(word);
            }
        }
    }
    words
}

/// Three-same: bits 28:24 are 01110, bit 21 is set and bit 10 is set. The class
/// is decided on the encoding, not on what this engine decodes it to, so a word
/// the decoder itself rejects still counts as one this class must answer. The
/// bit-10 test matters: without it the same bits also sweep up the classes
/// whose bit 10 is clear, and the count then overstates the class.
fn is_three_same(word: u32) -> bool {
    (word >> 24) & 0x1f == 0x0e && (word >> 21) & 1 == 1 && (word >> 10) & 1 == 1
}

/// `None` when the word translates, `Some(reason)` when it is refused. A
/// refusal for any other reason aborts the run: a census that counted a
/// different failure as a refusal would understate what is missing.
fn refusal(word: u32) -> Option<String> {
    let mut map = CodeMap::new();
    let mut body = word.to_le_bytes().to_vec();
    body.extend_from_slice(&0xd65f_03c0u32.to_le_bytes()); // ret
    map.insert(0x1000, body).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(0x1000);
    context.registers = [0; 31];
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    match runtime.call(0x1000, &mut context) {
        Ok(_) => None,
        Err(error) => {
            let text = format!("{error}");
            assert!(
                text.to_lowercase().contains("unsupported"),
                "{word:#010x} failed for a reason that is not a refusal: {text}"
            );
            Some(text)
        }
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

/// Refuse to measure with a binary older than the sources it was built from.
///
/// Cargo decides freshness from mtimes, and an edit that lands in the same
/// second as a build can look older than the build: the old binary is then
/// reused and the run prints the previous edit's answer, which is how a filter
/// fix was once reported as not applied. Cleaning does not always clear it. So
/// the binary checks itself against every source file beside it, and a tie
/// counts as stale because a tie cannot prove which came first.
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
            } else if name.ends_with(".rs") || name == "Cargo.toml" {
                if let Ok(stamp) = entry.metadata().and_then(|m| m.modified()) {
                    if stamp > newest.0 {
                        *newest = (stamp, path.display().to_string());
                    }
                }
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

fn main() {
    assert_not_stale();
    let path = std::env::args()
        .nth(1)
        .expect("usage: three_same_census <file>");
    let bytes = std::fs::read(&path).expect("read the file");
    let words = executable_words(&bytes);
    let three_same: Vec<u32> = words
        .iter()
        .copied()
        .filter(|w| is_three_same(*w))
        .collect();
    let decoded = three_same
        .iter()
        .filter(|w| matches!(decode(**w, 0), Ok(Arm64Instruction::VectorThreeSame { .. })))
        .count();
    let mut by_opcode: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    let mut refused = 0u32;
    let mut refused_words = Vec::new();
    let mut refused_decoded_here = 0u32;
    for word in &three_same {
        let entry = by_opcode.entry((word >> 10) & 0x3f).or_insert((0, 0));
        entry.1 += 1;
        if refusal(*word).is_some() {
            refused += 1;
            entry.0 += 1;
            refused_words.push(*word);
            if matches!(
                decode(*word, 0),
                Ok(Arm64Instruction::VectorThreeSame { .. })
            ) {
                refused_decoded_here += 1;
            }
        }
    }
    println!("file {path}");
    println!("sha256 {}", sha256(&path));
    println!("executable words {}", words.len());
    println!(
        "three-same {} decoded-as-three-same {} refused {}",
        three_same.len(),
        decoded,
        refused
    );
    println!(
        "of those refused, {refused_decoded_here} decode as a three-same instruction and \
         {} do not, so they belong to another class the same bits also reach",
        refused - refused_decoded_here
    );
    println!("refused words, with what this decoder makes of each:");
    for word in &refused_words {
        println!("  {word:#010x}  {:?}", decode(*word, 0));
    }
    println!("refused by bits 15:10 (refused, seen):");
    for (opcode, (bad, seen)) in by_opcode {
        if bad > 0 {
            println!("  {opcode:>3}  {bad:>4} of {seen:>4}");
        }
    }
}
