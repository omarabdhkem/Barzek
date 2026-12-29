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
//!
//! Two tests, because the engine has two translation paths and a green test only
//! speaks for the one it takes. The first goes through `translate`, the
//! single-body path. The runtime and `code_map_for` call `translate_unit`, and
//! that path emits addresses the single-body one never reaches: the
//! return-address dispatch (`emit_unit_return_dispatch`) and the
//! fall-off-the-end fault site (`store_fault_site`, which the unit path calls
//! with the body's own address while the single-body path passes a literal
//! zero). **So the single-body test cannot see the unit path, and a green
//! single-body test is not evidence about the path the runtime uses.** The
//! second test builds a unit with a `bl` in it that falls off the end of its
//! body, and compares bytes at two addresses.

use translation_core::guest::images::{LOAD_CONST, constant_image};
use translation_core::{
    TranslationBackend, TranslationRequest, TranslationUnit, TranslatorBackend, UnitBody,
};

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

/// Every run of bytes where two translations differ, so a report can say how many
/// sites are responsible rather than only where the first one is.
fn differing_runs(a: &[u8], b: &[u8]) -> Vec<String> {
    let mut runs = Vec::new();
    let mut start = None;
    for at in 0..a.len().min(b.len()) {
        if a[at] != b[at] {
            start.get_or_insert(at);
        } else if let Some(from) = start.take() {
            runs.push(format!("{from}..{at}"));
        }
    }
    if let Some(from) = start {
        runs.push(format!("{from}..{}", a.len()));
    }
    runs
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
        "the translation of one function differs between two addresses at {:?}: {}",
        differing_runs(&at_a, &at_b),
        first_difference(&at_a, &at_b)
    );
}

/// `bl` to the second body, then two instructions that are not a terminator: the
/// caller falls off the end of its body, which is what makes the unit path emit a
/// fault site, and it holds a `bl`, which is what makes it emit the return-address
/// dispatch. The second body returns.
const CALLER: [u32; 3] = [0x9400_0003, 0xd280_0020, 0xd280_0040];
const CALLEE: [u32; 1] = [0xd65f_03c0];

fn unit_at(address: u64) -> Vec<u8> {
    let caller: Vec<u8> = CALLER.iter().flat_map(|word| word.to_le_bytes()).collect();
    let callee: Vec<u8> = CALLEE.iter().flat_map(|word| word.to_le_bytes()).collect();
    let bodies = [
        UnitBody {
            address,
            code: &caller,
        },
        UnitBody {
            address: address + 12,
            code: &callee,
        },
    ];
    let unit = TranslationUnit::new(&bodies, address);
    let backend = TranslatorBackend::new();
    backend
        .translate_unit(&unit)
        .expect("the translator accepts the unit")
        .into_code()
        .expect("the translator emitted code")
        .to_vec()
}

#[test]
fn a_unit_with_a_call_and_a_falling_off_emits_the_same_bytes_at_two_addresses() {
    let at_a = unit_at(A);
    let at_b = unit_at(B);
    assert_eq!(
        at_a,
        at_b,
        "the translation of one unit differs between two addresses at {:?}: {}",
        differing_runs(&at_a, &at_b),
        first_difference(&at_a, &at_b)
    );
}
