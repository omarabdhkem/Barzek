//! Step 2 of the Advanced SIMD milestone: glibc's own `strchr`, run by the
//! engine, answering what qemu answers.
//!
//! `strchr` is 172 bytes cut unaltered from the pinned libc - see
//! `tests/fixtures/libc/README.md` for the provenance and the digest. It is a
//! leaf: no branch in the body leaves it, so it needs no second region.
//!
//! The cases are chosen by the body's branches rather than by the fixture's
//! shape. `strchr` compares a whole vector at a time: a match inside the first
//! aligned sixteen bytes returns from the fast path at `+0x30`, and anything
//! later is found by the loop at `+0x50`. This test had three cases until the
//! loop was found to be broken - all three matches sat in the first sixteen
//! bytes, so the loop never ran and the differential passed over a body that
//! answered null for every match past the first vector. The five cases below
//! cover the fast path, the loop, the last byte before the terminator, an
//! absent needle and an empty string.
//!
//! The expected answers are qemu's, from the same bytes embedded in a
//! freestanding aarch64 program (`scripts/strchr-oracle-caller.py`). The pointer
//! offset is compared as well as the value, because a search that finds the byte
//! at the wrong place is a wrong answer that a "found" check would pass.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const STRCHR: &[u8] = include_bytes!("fixtures/libc/strchr.aarch64.bin");
const STRCHR_SHA256: &str = "6c477a2825060331b29dd7f076e586102dc9cf31db1845f01a83df02438e76d8";

const BODY: u64 = 0x1000_0000;
const HAYSTACK: u64 = 0x2000_0000;

/// The haystacks the oracle's caller uses, so both sides search the same bytes.
const SHORT: &[u8] = b"hello world\0";
const LONG: &[u8] = b"abcdefghijklmnopqrstuvwxyz\0";
const EMPTY: &[u8] = b"\0";

/// The needle, the haystack and the offset qemu's run answered for each pair,
/// with `None` for the null an absent needle returns. The fourth case is the
/// one the body's loop answers: `q` sits at index 16, past the first vector.
const CASES: [(&[u8], u8, Option<u64>); 6] = [
    (SHORT, b'h', Some(0)),
    (SHORT, b'd', Some(10)),
    (SHORT, b'z', None),
    (LONG, b'q', Some(16)),
    (LONG, b'z', Some(25)),
    (EMPTY, b'a', None),
];

/// The haystack, padded to a whole vector.
///
/// `strchr` aligns the pointer down and loads sixteen bytes from the aligned
/// address, so a haystack shorter than one vector faults on a read that libc
/// expects the page to absorb. The padding is zeros, and the search stops at the
/// first zero anyway, so it cannot change an answer.
fn sandbox(text: &[u8]) -> GuestMemory {
    let mut bytes = text.to_vec();
    while !bytes.len().is_multiple_of(16) {
        bytes.push(0);
    }
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(HAYSTACK, bytes)
        .expect("the haystack maps");
    memory
}

fn map() -> CodeMap {
    let mut map = CodeMap::new();
    map.insert(BODY, STRCHR.to_vec())
        .expect("the fixture maps at its own base");
    map
}

fn translated(memory: &mut GuestMemory, needle: u8) -> u64 {
    let runtime = TranslationRuntime::new(map());
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[0] = HAYSTACK;
    context.registers[1] = u64::from(needle);
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime.call(BODY, &mut context).expect("the body returns")
}

fn interpreted(memory: &mut GuestMemory, needle: u8) -> u64 {
    let plan = ReferenceInterpreter::compile_at(STRCHR, BODY).expect("the body compiles");
    plan.execute_with_state(
        [HAYSTACK, u64::from(needle), 0, 0, 0, 0],
        memory,
        MAX_EXECUTION_STEPS,
    )
    .expect("the interpreter runs the body")
    .registers[0]
}

#[test]
fn the_fixture_is_the_bytes_it_says_it_is() {
    assert_eq!(STRCHR.len(), 172);
    assert_eq!(
        sha256_hex(STRCHR),
        STRCHR_SHA256,
        "the committed strchr fixture changed; see tests/fixtures/libc/README.md"
    );
}

#[test]
fn glibcs_own_strchr_answers_what_qemu_answers() {
    // The expected values are qemu's, from the same bytes in a freestanding
    // aarch64 program. Both backends are held to them independently: agreeing
    // with each other is not the check, because they share the decoder.
    for (text, needle, expected) in CASES {
        let want = expected.map(|offset| HAYSTACK + offset).unwrap_or(0);
        let mut memory = sandbox(text);
        assert_eq!(
            translated(&mut memory, needle),
            want,
            "the translator on needle {needle:#04x}"
        );
        let mut memory = sandbox(text);
        assert_eq!(
            interpreted(&mut memory, needle),
            want,
            "the interpreter on needle {needle:#04x}"
        );
    }
}

/// The same answers, printed for `scripts/strchr-oracle-check.py` to read
/// beside qemu's. This test asserts nothing: its output is the input to the
/// comparison, and the comparison is what fails when the two sides disagree.
#[test]
fn report_the_answers_for_the_oracle_harness() {
    // The base first, so the check script can turn the engine's absolute
    // answers into the offsets the qemu caller reports without pinning the
    // number in two files.
    println!("engine haystack 0x{HAYSTACK:08x}");
    for (index, (text, needle, _)) in CASES.iter().enumerate() {
        let mut memory = sandbox(text);
        let translated_found = translated(&mut memory, *needle);
        let mut memory = sandbox(text);
        let interpreted_found = interpreted(&mut memory, *needle);
        println!(
            "engine case {index} needle 0x{needle:02x}: translator 0x{translated_found:08x} \
             interpreter 0x{interpreted_found:08x}"
        );
    }
}

/// SHA-256, written out here so the fixture's digest does not pull a dependency
/// into this crate for one assertion.
fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = input.to_vec();
    let bit_len = (input.len() as u64) * 8;
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes(word.try_into().expect("four bytes"));
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v[7] = v[6];
            v[6] = v[5];
            v[5] = v[4];
            v[4] = v[3].wrapping_add(t1);
            v[3] = v[2];
            v[2] = v[1];
            v[1] = v[0];
            v[0] = t1.wrapping_add(t2);
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}
