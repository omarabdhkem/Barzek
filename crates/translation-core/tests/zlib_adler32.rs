//! Step 7: a real function from zlib, checked against zlib's own answer.
//!
//! `adler32_z` is zlib's adler32 loop, cut unaltered from the Debian arm64 build
//! of zlib 1.2.13 - see `tests/fixtures/zlib/README.md` for the package, the
//! object's digest, the symbol's vaddr and size, the extraction, and zlib's
//! licence. Nothing here implements adler32. The expected numbers are zlib's,
//! produced by zlib's own C implementation, so a match is the engine agreeing
//! with zlib rather than with itself.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, TranslationRuntime,
};

const FIXTURE: &[u8] = include_bytes!("fixtures/zlib/adler32_z.aarch64.bin");
const FIXTURE_SHA256: &str = "eafd4149a111b33f3cb98b8b25014e1acc00c72c337ab3a668644ca1f78b4468";
const CODE: u64 = 0x1000_0000;
const BUFFER: u64 = 0x8000;

fn adler32(input: &[u8]) -> u64 {
    let mut map = CodeMap::new();
    map.insert(CODE, FIXTURE.to_vec())
        .expect("the fixture maps");
    let mut memory = GuestMemory::new().expect("guest memory");
    if !input.is_empty() {
        memory
            .map_region(BUFFER, input.to_vec())
            .expect("the input maps");
    }
    let mut context = GuestContext::entered_at(CODE);
    // zlib's entry state: `adler` is 1 before any byte is seen.
    context.registers[0] = 1;
    context.registers[1] = BUFFER;
    context.registers[2] = input.len() as u64;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    TranslationRuntime::new(map)
        .call(CODE, &mut context)
        .expect("the real function returns a value rather than an error")
}

#[test]
fn the_fixture_is_the_bytes_it_says_it_is() {
    // A committed binary is only a fixture if it cannot change quietly: the
    // digest below is the one recorded in the README beside it.
    assert_eq!(FIXTURE.len(), 1476);
    assert_eq!(
        sha256_hex(FIXTURE),
        FIXTURE_SHA256,
        "the committed zlib fixture changed; see tests/fixtures/zlib/README.md"
    );
}

#[test]
fn zlibs_own_adler32_answers_what_zlib_answers() {
    // Empty, one byte, a sentence, and a buffer past zlib's 5552-byte NMAX block
    // so the loop's carry path runs rather than only the straight line. Each
    // expected value is zlib's own, with the command that produced it recorded
    // in the fixture README.
    assert_eq!(adler32(b""), 0x1, "adler32 of nothing is the initial value");
    assert_eq!(adler32(b"a"), 0x0062_0062, "one byte");
    assert_eq!(adler32(b"hello world"), 0x1a0b_045d, "hello world");
    assert_eq!(
        adler32(&vec![b'x'; 6000]),
        0x1da4_fd17,
        "6000 bytes, past NMAX: the carry path runs"
    );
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
        for (index, word) in chunk.chunks(4).enumerate() {
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}
