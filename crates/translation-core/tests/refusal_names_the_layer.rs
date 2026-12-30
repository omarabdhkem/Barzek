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
    // `str q8, [x7, w27, sxtw]`: the decoder refuses it, so the engine cannot
    // read the instruction at all. This was `stur q20, [x5, #0xbc]` until the
    // unscaled vector form was modelled, at which point that word became
    // readable and the example had to be one the decoder still refuses. The
    // vector register-offset form is that word.
    let undecoded = refusal(&[0x3cbb_c8e8]);
    assert!(
        undecoded.contains("unsupported ARM64 instruction"),
        "the decoder's refusal says it cannot read the word: {undecoded}"
    );
    assert!(
        !undecoded.contains("no lowering"),
        "and it does not claim the translator refused something it never saw: {undecoded}"
    );

    // `stp d0, d1, [x2]`: the decoder reads it as a 64-bit vector pair, and the
    // translator carries only the 128-bit pair, so it is read and not emitted.
    assert!(
        translation_core::arm64::decode(0x6d00_0440, 0).is_ok(),
        "the decoder accepts the 64-bit vector pair"
    );
    let not_lowered = refusal(&[0x6d00_0440]);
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
        translation_core::arm64::decode(0x3cbb_c8e8, 0),
        Err(TranslationError::UnsupportedInstruction { .. })
    ));
}
