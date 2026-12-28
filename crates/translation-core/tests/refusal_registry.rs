//! Every word the repository uses as a *refusal* example, in one place.
//!
//! Six fixtures expired in one night because an instruction they named as
//! unsupported became supported: each one failed in its own file, looking like a
//! regression rather than like a fixture that had done its job. This file is the
//! registry that expires first and expires *once*: it names every word the
//! repository relies on being refused, and it fails the moment one of them starts
//! to lower.
//!
//! The rule the fixtures follow, and the reason the words here are what they are:
//! a fixture that pins "unsupported" has to name an instruction the engine will
//! never support. This engine targets baseline AArch64, so SVE and SME are the
//! words that qualify; an instruction the decoder may learn later does not.
//!
//! When this test fails, the fix is not to delete the entry. Either the word
//! moved out of the "never" set - in which case the fixtures that use it need a
//! different word and this registry needs that word - or the lowering is wrong.

use translation_core::{
    InterpreterBackend, TranslationBackend, TranslationError, TranslationRequest, TranslatorBackend,
};

/// The SVE word from libunwind's ZA code, used by `arm64.rs`, `backend.rs`,
/// `runtime.rs` and the proxy-bridge end-to-end image as their unsupported
/// example.
const SVE_WORD: u32 = 0x04e0_e3e0;

fn body(word: u32) -> Vec<u8> {
    [word, 0xd65f_03c0]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

#[test]
fn the_words_the_fixtures_rely_on_being_refused_are_still_refused() {
    let cases: [(u32, &str); 1] = [(
        SVE_WORD,
        "SVE: `arm64.rs`, `backend.rs`, `runtime.rs`, `e2e_native_bridge.rs`",
    )];

    for (word, where_used) in cases {
        let code = body(word);
        let refused = matches!(
            TranslatorBackend::new().translate(&TranslationRequest {
                code: &code,
                guest_address: 0x1000,
            }),
            Err(TranslationError::UnsupportedInstruction { .. })
        );
        assert!(
            refused,
            "{word:#010x} is used as the unsupported example by {where_used}, and it is no longer \
             refused. Either it moved out of the never-supported set, in which case those fixtures \
             need a word that cannot expire and this registry needs it, or the lowering is wrong."
        );

        // The interpreter refuses it too, so the two backends cannot disagree
        // about which words are outside the subset.
        let interpreted = matches!(
            InterpreterBackend::new().translate(&TranslationRequest {
                code: &code,
                guest_address: 0x1000,
            }),
            Err(TranslationError::UnsupportedInstruction { .. })
        );
        assert!(interpreted, "{word:#010x}: the interpreter refuses it too");
    }
}
