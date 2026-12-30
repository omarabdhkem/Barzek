//! A refusal says which side refused.
//!
//! The decoder refusing a word and the translator refusing to emit one are
//! different problems: the first means the engine cannot read the instruction,
//! the second means it read it and cannot lower it. They used to share one
//! error, so the only way to tell them apart was to read the call stack - and a
//! reader who guesses wrong spends the morning in the wrong file.

use translation_core::{CodeMap, GuestContext, GuestMemory, TranslationError, TranslationRuntime};

const BODY: u64 = 0x1000;

fn refusal(words: &[u32]) -> String {
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let mut map = CodeMap::new();
    map.insert(BODY, bytes).expect("one region");
    let runtime = TranslationRuntime::new(map);
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut context = GuestContext::entered_at(BODY);
    context.sp = memory.stack_pointer();
    context.memory = &mut memory;
    match runtime.call(BODY, &mut context) {
        Ok(_) => panic!("the body has to be refused"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn a_word_the_decoder_does_not_know_reads_differently_from_one_it_cannot_emit() {
    // `0xbc231800`: a vector store whose `option` field is 000, which the
    // architecture leaves unallocated, so the decoder refuses it and the engine
    // cannot read the instruction at all. This example has moved twice as the
    // vector forms landed - it was `stur q20, [x5, #0xbc]`, then
    // `str q8, [x7, w27, sxtw]`, both of which are modelled now - and an
    // unallocated encoding is the one example that cannot become readable by
    // modelling something.
    let undecoded = refusal(&[0xbc23_1800]);
    assert!(
        undecoded.contains("unsupported ARM64 instruction"),
        "the decoder's refusal says it cannot read the word: {undecoded}"
    );
    assert!(
        !undecoded.contains("no lowering"),
        "and it does not claim the translator refused something it never saw: {undecoded}"
    );

    // The translator's refusal, asserted on the error itself rather than through
    // a word. It used to be shown with a live example - the 128-bit pair, then
    // the 64-bit pair, then `sqadd` - and each of those became lowerable as the
    // engine grew, which is the point of the engine growing. In the 8 KiB of
    // libc text around the string bodies - the window this was checked in, not
    // the corpus - every word the decoder accepts is lowered, so there is no
    // example to hand there. That says nothing about the other 9,325 functions;
    // the corpus-wide count is a separate measurement and has not been taken.
    // So the second half is built from the error, and the day a
    // decoded-but-unlowered word turns up the live form can come back.
    let not_lowered = TranslationError::NotLowered {
        word: 0x4e26_6c20,
        offset: 0,
    }
    .to_string();
    assert!(
        not_lowered.contains("no lowering"),
        "the translator's refusal says it read the word and cannot emit it: {not_lowered}"
    );
    assert!(
        !not_lowered.contains("unsupported ARM64 instruction"),
        "and it does not read like the decoder's: {not_lowered}"
    );

    // The variants are the machine-readable half of the same distinction.
    assert!(matches!(
        translation_core::arm64::decode(0xbc23_1800, 0),
        Err(TranslationError::UnsupportedInstruction { .. })
    ));
}
