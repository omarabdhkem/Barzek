//! The body at `0xa44c0`: the strlen variant `envz_merge` calls, cut from the
//! pinned libc, run by both backends and held to the length its input has.
//!
//! This is the fixture the Advanced SIMD milestone did not have. The body was
//! found by a run rather than by a plan: `envz_merge` translated and then died
//! inside its callee, and the callee refused word `0x0e214022` at `+0x68` -
//! which capstone reads as `addhn v2.8b, v1.8h, v1.8h` - and the same word again
//! at `+0x7c`. Before the narrowing add was lowered, this test failed on that
//! word at code offset 104; the refusal was the whole body's, so nothing here
//! could pass by avoiding the instruction.
//!
//! The expected answers are the strings' own lengths, which nothing in the
//! engine computed: the body is a strlen, so the only thing a correct run can
//! return is the number of bytes before the terminator. The four cases reach the
//! body's four paths - a match in the first vector, one in the second, one past
//! the second (the `addhn` loop), and an unaligned start - so a lowering that
//! got the lane width or the destination half wrong fails on one of them rather
//! than passing on the fast path.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const STRLEN: &[u8] = include_bytes!("fixtures/libc/strlen-narrow.aarch64.bin");
const STRLEN_SHA256: &str = "9e2736c4a924ccd9875fae2babdba035768fd091703eec6da1a72dcba2988d8f";

const BODY: u64 = 0x1000_0000;
const TEXT: u64 = 0x2000_0000;
/// The mapping behind the string: the body reads whole sixteen-byte vectors, so
/// the bytes after the terminator have to exist and be zero.
const SLACK: usize = 4096;

fn sandbox(text: &[u8], at: usize) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    let mut region = vec![0u8; SLACK];
    region[at..at + text.len()].copy_from_slice(text);
    memory.map_region(TEXT, region).expect("the text maps");
    memory
}

fn translated(memory: &mut GuestMemory, pointer: u64) -> u64 {
    let mut map = CodeMap::new();
    map.insert(BODY, STRLEN.to_vec()).expect("the fixture maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[0] = pointer;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime.call(BODY, &mut context).expect("the body returns")
}

fn interpreted(memory: &mut GuestMemory, pointer: u64) -> u64 {
    let plan = ReferenceInterpreter::compile_at(STRLEN, BODY).expect("the body compiles");
    plan.execute_with_state([pointer, 0, 0, 0, 0, 0], memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body")
        .registers[0]
}

/// A string whose terminator sits where the case wants it, filled with bytes no
/// part of the body could mistake for a zero.
fn filler(length: usize) -> Vec<u8> {
    (0..length)
        .map(|index| 0xa1u8.wrapping_add(index as u8))
        .collect()
}

#[test]
fn the_fixture_is_the_bytes_it_says_it_is() {
    assert_eq!(
        STRLEN.len(),
        168,
        "42 words, the FDE range 0xa44c0..0xa4568"
    );
    assert_eq!(sha256_hex(STRLEN), STRLEN_SHA256);
}

#[test]
fn the_body_answers_every_string_it_is_given() {
    let long = filler(40);
    let second = filler(20);
    let cases: [(&[u8], usize); 4] = [(b"hello", 0), (&second[..], 0), (&long[..], 0), (b"abc", 3)];
    for (text, at) in cases {
        let pointer = TEXT + at as u64;
        let mut memory = sandbox(text, at);
        let by_translator = translated(&mut memory, pointer);
        let mut memory = sandbox(text, at);
        let by_interpreter = interpreted(&mut memory, pointer);
        assert_eq!(
            by_translator,
            text.len() as u64,
            "the translator: a string of {} bytes at offset {at}",
            text.len()
        );
        assert_eq!(
            by_interpreter,
            text.len() as u64,
            "the interpreter: a string of {} bytes at offset {at}",
            text.len()
        );
    }
}

#[test]
fn the_empty_string_answers_zero() {
    let mut memory = sandbox(b"", 0);
    assert_eq!(translated(&mut memory, TEXT), 0, "the translator");
    let mut memory = sandbox(b"", 0);
    assert_eq!(interpreted(&mut memory, TEXT), 0, "the interpreter");
}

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
