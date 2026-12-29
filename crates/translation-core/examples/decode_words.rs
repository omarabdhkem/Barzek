//! Decode every aligned word of a file and print what this engine makes of it.
//!
//! One line per word: the file offset, the word, and either the decoded
//! instruction with its fields or the refusal. The point is to compare this
//! against an independent disassembler over a real binary - a decode bug is
//! invisible to both backends, because they share the decoder, so the only
//! opinion that can catch one is somebody else's.
//!
//!     cargo run -p translation-core --example decode_words -- <file>

use std::io::{BufWriter, Write};

fn main() {
    let mut arguments = std::env::args().skip(1);
    let Some(path) = arguments.next() else {
        eprintln!("usage: decode_words <file>");
        std::process::exit(2);
    };
    let bytes = std::fs::read(&path).expect("read the file");
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let mut word = [0u8; 4];
    for (index, chunk) in bytes.chunks_exact(4).enumerate() {
        word.copy_from_slice(chunk);
        let offset = index * 4;
        let value = u32::from_le_bytes(word);
        match translation_core::arm64::decode(value, offset) {
            Ok(instruction) => {
                writeln!(out, "{offset:x} {value:08x} OK {instruction:?}").expect("write");
            }
            Err(error) => {
                writeln!(out, "{offset:x} {value:08x} ERR {error:?}").expect("write");
            }
        }
    }
}
