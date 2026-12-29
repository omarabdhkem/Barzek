//! Step 4 of the repair plan: the translated code reads the library's address at
//! run time, so the same function translated at two addresses emits the same
//! bytes.
//!
//! The test compares bytes, not behaviour, and that is deliberate: once each
//! library has a reserved range (step 3) a behaviour test can pass for free,
//! because the address a translation was compiled at happens to be the address
//! the object is loaded at. Bytes cannot pass for free. If two addresses produce
//! two different translations, the cache is keyed by something the code carries
//! rather than by the code, and a second load of the same object cannot use the
//! first load's work.

use translation_core::guest::images::{LOAD_CONST, constant_image};
use translation_core::{TranslationBackend, TranslationRequest, TranslatorBackend};

/// Two addresses a library could be given, one window apart.
const A: u64 = 0x0000_0001_0000_0000;
const B: u64 = 0x0000_0001_1000_0000;

fn translated_at(code: &[u8], address: u64) -> Vec<u8> {
    let backend = TranslatorBackend::new();
    backend
        .translate(&TranslationRequest {
            code,
            guest_address: address,
        })
        .expect("the translator accepts the body")
        .code()
        .expect("the translator emitted code")
        .to_vec()
}

/// The first byte where two translations differ, with both windows around it.
fn first_difference(a: &[u8], b: &[u8]) -> String {
    if a.len() != b.len() {
        return format!("lengths differ: {} and {}", a.len(), b.len());
    }
    match a
        .iter()
        .zip(b.iter())
        .position(|(left, right)| left != right)
    {
        None => "none".to_string(),
        Some(at) => {
            let from = at.saturating_sub(4);
            let to = (at + 8).min(a.len());
            format!(
                "byte {at} of {}: a {:#04x?} vs b {:#04x?}",
                a.len(),
                &a[from..to],
                &b[from..to]
            )
        }
    }
}

#[test]
fn the_same_function_emits_the_same_bytes_at_two_addresses() {
    let image = constant_image(0xaaaa_0000_1111_2222);
    let code = &image[LOAD_CONST as usize..LOAD_CONST as usize + 12];

    let at_a = translated_at(code, A);
    let at_b = translated_at(code, B);
    assert_eq!(
        at_a,
        at_b,
        "the translation of one function differs between two addresses: {}",
        first_difference(&at_a, &at_b)
    );
}
