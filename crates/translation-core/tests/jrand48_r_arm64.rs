//! Step 8: a real function from glibc, checked against the LCG glibc documents.
//!
//! `jrand48_r` and the `__drand48_iterate` it calls are cut unaltered from the
//! pinned Debian arm64 build of libc - see `tests/fixtures/libc/README.md` for
//! the package, the object's digest, the two symbols' vaddrs and sizes, and the
//! extraction. Nothing here implements the LCG: the expected states below are
//! `X(n+1) = (A * X(n) + C) mod 2^48` with `A = 0x5DEECE66D` and `C = 0xB`, which
//! is the generator `drand48(3)` specifies, and the result is `X(n+1) >> 16`.
//!
//! The second call is fed the state the first one left, so the run exercises the
//! carry through the three shorts rather than a single step from a constant.

use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const ITERATE: &[u8] = include_bytes!("fixtures/libc/drand48_iterate.aarch64.bin");
const JRAND: &[u8] = include_bytes!("fixtures/libc/jrand48_r.aarch64.bin");
const ITERATE_SHA256: &str = "6911b9a14d7ccbdb8770dd4c220900c0410c163501acb62c7e7be2ef300ca5d0";
const JRAND_SHA256: &str = "e1db330c5ef4020a533d88c27dd58a52eb868d6e3671303793ef484530bbdb3f";

/// The two bodies keep the object's own relative layout: `jrand48_r` reaches
/// `__drand48_iterate` with a `bl` whose displacement is fixed in the fixture.
const BASE: u64 = 0x1000_0000;
const ITERATE_AT: u64 = BASE + 0x390a0;
const JRAND_AT: u64 = BASE + 0x3ace0;

const STATE: u64 = 0x2000_0000;
const BUFFER: u64 = 0x2000_1000;
const RESULT: u64 = 0x2000_2000;

struct Run {
    /// The value `jrand48_r` returned: 0 on success.
    returned: u64,
    /// The `long int` it stored through its third argument.
    result: i64,
    /// The 48-bit state it left in the three shorts, as one word.
    state: u64,
}

/// One `jrand48_r(xsubi, buffer, result)` call over the fixture.
///
/// The state is the three shorts packed little-endian, which is what
/// `__drand48_iterate` reassembles with its `ldrh`/`orr`/`ubfm` sequence. The
/// buffer is left as it is, so the first call finds its `initialized` flag clear
/// and takes the path that stores A and C into it, and the second call finds it
/// set and takes the multiply path.
fn call(runtime: &TranslationRuntime, memory: &mut GuestMemory, state: u64) -> Run {
    memory
        .write_u64(STATE, state)
        .expect("the state word writes");
    let mut context = GuestContext::entered_at(JRAND_AT);
    context.registers[0] = STATE;
    context.registers[1] = BUFFER;
    context.registers[2] = RESULT;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    let returned = runtime
        .call(JRAND_AT, &mut context)
        .expect("the real function returns a value rather than an error");
    let memory = unsafe {
        // SAFETY: the block has returned, so the runtime holds no reference to
        // the memory it was handed.
        &*context.memory
    };
    Run {
        returned,
        result: memory.read_u64(RESULT).expect("the result word reads") as i64,
        state: memory.read_u64(STATE).expect("the state word reads") & 0xffff_ffff_ffff,
    }
}

/// The same call through the reference interpreter, which follows the `bl` into
/// the second body when both are compiled as one unit.
fn interpreted_call(memory: &mut GuestMemory, state: u64) -> Run {
    memory
        .write_u64(STATE, state)
        .expect("the state word writes");
    let plan =
        ReferenceInterpreter::compile_unit(&[(ITERATE_AT, ITERATE), (JRAND_AT, JRAND)], JRAND_AT)
            .expect("the interpreter compiles both bodies as one unit");
    let out = plan
        .execute_with_state(
            [STATE, BUFFER, RESULT, 0, 0, 0],
            memory,
            MAX_EXECUTION_STEPS,
        )
        .expect("the interpreter runs the body and its callee");
    Run {
        returned: out.registers[0],
        result: memory.read_u64(RESULT).expect("the result word reads") as i64,
        state: memory.read_u64(STATE).expect("the state word reads") & 0xffff_ffff_ffff,
    }
}

fn fixtures() -> (GuestMemory, TranslationRuntime) {
    let mut map = CodeMap::new();
    map.insert(ITERATE_AT, ITERATE.to_vec())
        .expect("__drand48_iterate maps at its own vaddr");
    map.insert(JRAND_AT, JRAND.to_vec())
        .expect("jrand48_r maps at its own vaddr");
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(STATE, 16).expect("the state maps");
    memory.map_zeroed(BUFFER, 64).expect("the buffer maps");
    memory.map_zeroed(RESULT, 16).expect("the result maps");
    let runtime = TranslationRuntime::new(map);
    (memory, runtime)
}

#[test]
fn the_fixtures_are_the_bytes_they_say_they_are() {
    // A committed binary is only a fixture if it cannot change quietly: both
    // digests are the ones recorded in the README beside them.
    assert_eq!(ITERATE.len(), 112);
    assert_eq!(JRAND.len(), 68);
    assert_eq!(
        sha256_hex(ITERATE),
        ITERATE_SHA256,
        "the committed __drand48_iterate fixture changed; see tests/fixtures/libc/README.md"
    );
    assert_eq!(
        sha256_hex(JRAND),
        JRAND_SHA256,
        "the committed jrand48_r fixture changed; see tests/fixtures/libc/README.md"
    );
}

/// The whole answer of one call, as the numbers the test asserts.
struct Answers {
    returned: u64,
    result: i64,
    state: u64,
}

fn expected() -> [Answers; 2] {
    [
        Answers {
            returned: 0,
            result: 0x1902_d9ae,
            state: 0x1902_d9ae_ca17,
        },
        Answers {
            returned: 0,
            result: 0x689e_f830,
            state: 0x689e_f830_b5d6,
        },
    ]
}

#[test]
fn glibcs_own_jrand48_r_answers_what_the_generator_says() {
    // The two expected states are the generator's, not either backend's:
    // X(0) = 0x123456789abc, X(n+1) = (0x5DEECE66D * X(n) + 0xB) mod 2^48, and
    // the result is the top 32 bits of the new state.
    let expected = expected();

    // Both backends, because that is the convention every engine test keeps.
    // It is not additional assurance here: both backends carried the same
    // `lsl` bug, so their agreeing proves less than the pair agreeing
    // elsewhere, and the qemu leg is the part of this that can be wrong
    // independently.
    let (mut memory, runtime) = fixtures();
    let mut translated = Vec::new();
    let mut state = 0x1234_5678_9abc;
    for _ in 0..2 {
        let run = call(&runtime, &mut memory, state);
        state = run.state;
        translated.push(Answers {
            returned: run.returned,
            result: run.result,
            state: run.state,
        });
    }

    let mut interpreted = Vec::new();
    let mut state = 0x1234_5678_9abc;
    for _ in 0..2 {
        let run = interpreted_call(&mut memory, state);
        state = run.state;
        interpreted.push(Answers {
            returned: run.returned,
            result: run.result,
            state: run.state,
        });
    }

    for (index, (want, got)) in expected.iter().zip(translated.iter()).enumerate() {
        assert_eq!(
            (got.returned, got.result, got.state),
            (want.returned, want.result, want.state),
            "call {} through the translator",
            index + 1
        );
    }
    for (index, (want, got)) in expected.iter().zip(interpreted.iter()).enumerate() {
        assert_eq!(
            (got.returned, got.result, got.state),
            (want.returned, want.result, want.state),
            "call {} through the interpreter",
            index + 1
        );
    }
    for (index, (a, b)) in translated.iter().zip(interpreted.iter()).enumerate() {
        assert_eq!(
            (a.returned, a.result, a.state),
            (b.returned, b.result, b.state),
            "call {}: the two backends must agree",
            index + 1
        );
    }
}

/// Print the same six numbers the qemu caller prints, so `scripts/jrand48-oracle-check.py`
/// can compare the two sides. The test asserts them above; this only reports
/// them, and it prints whether or not it is asked to, because a test's output
/// is captured until something asks for it.
#[test]
fn report_the_answers_for_the_oracle_harness() {
    let (mut memory, runtime) = fixtures();
    let mut state = 0x1234_5678_9abc;
    for index in 0..2 {
        let run = call(&runtime, &mut memory, state);
        state = run.state;
        println!(
            "engine call {}: returned {:#x} result {:#x} state {:#014x}",
            index + 1,
            run.returned,
            run.result,
            run.state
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
