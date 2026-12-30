//! Step 4 of the Advanced SIMD milestone: the body at `0xa3d00`, run by the
//! engine, answering what qemu answers.
//!
//! 288 bytes cut unaltered from the pinned libc - see
//! `tests/fixtures/libc/README.md` for the provenance and the digest. The page
//! calls it "`strncpy`'s callee" because it has no symbol of its own; its first
//! four instructions splat `w1` across a vector and compare `x2` against 16, 64
//! and 4, and it stores sixteen bytes at a time, which is `memset`.
//!
//! The expected answers are qemu's, from the same bytes in a freestanding
//! aarch64 program (`scripts/memset-oracle-caller.py`): a 64-byte aligned
//! buffer, 37 bytes of `0x5a`, and the return value written back as an offset
//! from the buffer. qemu returns the buffer itself and fills exactly 37 bytes,
//! leaving the other 27 untouched - so the comparison is on the return value
//! and on every byte of the buffer, not only on the ones the store wrote.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const MEMSET: &[u8] = include_bytes!("fixtures/libc/memset.aarch64.bin");
const MEMSET_SHA256: &str = "5bef648459c2b65e04ce51a3cb5c0e22c65bf9ad29d8ca05d753b12d657c3c16";

const BODY: u64 = 0x1000_0000;
const BUFFER: u64 = 0x2000_0000;
const LENGTH: u64 = 37;
const FILL: u64 = 0x5a;

fn sandbox() -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(BUFFER, vec![0u8; 64])
        .expect("the buffer maps");
    memory
}

fn map() -> CodeMap {
    let mut map = CodeMap::new();
    map.insert(BODY, MEMSET.to_vec())
        .expect("the fixture maps at its own base");
    map
}

fn translated(memory: &mut GuestMemory) -> u64 {
    let runtime = TranslationRuntime::new(map());
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[0] = BUFFER;
    context.registers[1] = FILL;
    context.registers[2] = LENGTH;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime.call(BODY, &mut context).expect("the body returns")
}

fn interpreted(memory: &mut GuestMemory) -> u64 {
    let plan = ReferenceInterpreter::compile_at(MEMSET, BODY).expect("the body compiles");
    plan.execute_with_state([BUFFER, FILL, LENGTH, 0, 0, 0], memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body")
        .registers[0]
}

/// Every byte of the buffer, so a store that wrote past `maxlen` is visible.
fn buffer(memory: &GuestMemory) -> Vec<u8> {
    (0..64)
        .map(|index| memory.read_width(BUFFER + index, 1).expect("a byte") as u8)
        .collect()
}

#[test]
fn the_fixture_is_the_bytes_it_says_it_is() {
    assert_eq!(MEMSET.len(), 288);
    assert_eq!(sha256_hex(MEMSET), MEMSET_SHA256);
}

#[test]
fn the_callee_at_0xa3d00_answers_what_qemu_answers() {
    for (name, run) in [
        ("translator", translated as fn(&mut GuestMemory) -> u64),
        ("interpreter", interpreted as fn(&mut GuestMemory) -> u64),
    ] {
        let mut memory = sandbox();
        let returned = run(&mut memory);
        assert_eq!(returned, BUFFER, "{name}: the return value is the buffer");
        let bytes = buffer(&memory);
        assert_eq!(
            &bytes[..LENGTH as usize],
            &vec![FILL as u8; LENGTH as usize][..],
            "{name}: every byte up to the length was filled"
        );
        assert_eq!(
            &bytes[LENGTH as usize..],
            &vec![0u8; 64 - LENGTH as usize][..],
            "{name}: nothing past the length was touched"
        );
    }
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
