//! Print the words of one body the translator refuses: `lower_census <image> <base> <len>`.
use translation_core::{CodeMap, TranslationRuntime};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&a[0]).expect("image");
    let base = u64::from_str_radix(a[1].trim_start_matches("0x"), 16).unwrap();
    let len: usize = a[2].parse().unwrap();
    let mut map = CodeMap::new();
    map.insert(base, bytes).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut refused = 0;
    for i in 0..len / 4 {
        let addr = base + (i as u64) * 4;
        if let Err(e) = runtime.translates(addr) {
            refused += 1;
            println!("{addr:#x}: <refused: {e}>");
        }
    }
    println!("refused {refused} of {}", len / 4);
}
