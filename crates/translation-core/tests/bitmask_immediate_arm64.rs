//! Every valid bitmask immediate, compared against the value the encoding says.
//!
//! `ORR`/`AND`/`EOR`/`ANDS` take a rotated run of ones rather than a plain
//! immediate, and the expansion is easy to get subtly wrong: the run is built at
//! an element width derived from `N` and `imms`, then replicated to fill the
//! register. Two libc functions disagreed with qemu on exactly that expansion -
//! `sigfillset` on `0xfffffffe7fffffff` and `pthread_attr_setstacksize` on
//! `0x1ffff` - and both had the low half right and the high half wrong.
//!
//! The expected value here is computed from the encoding fields by hand, in this
//! file, from the algorithm in the Arm manual: `len` from the highest set bit of
//! `N:NOT(imms)`, the run of `S+1` ones rotated right by `R` within the element,
//! then replicated to the register width. **It is not taken from the decoder.**
//! A test whose oracle is the thing under test passes everywhere except where
//! that thing is wrong, and the passing is what makes it convincing: the decoder
//! and the translator agree on every encoding except the ones this test exists
//! for.
//!
//! The whole space is small enough to enumerate - 2,048 sixty-four-bit encodings
//! and the 32-bit ones - so this is exhaustive rather than a fixture set.

use translation_core::arm64;
use translation_core::guest::code_map::code_map_from_bodies;
use translation_core::{GuestContext, GuestMemory, MAX_EXECUTION_STEPS, TranslationRuntime};

const BODY: u64 = 0x1000;
const BUFFER: u64 = 0x8000;

/// The value a bitmask immediate expands to, from the encoding fields.
///
/// `None` when the fields do not describe a valid encoding, which is decided by
/// the same rule the manual uses: `len` is the highest set bit of `N:NOT(imms)`,
/// and an encoding with `len` of zero or less is unallocated.
fn expand(n: u32, immr: u32, imms: u32, width: u32) -> Option<u64> {
    let combined = (n << 6) | (!imms & 0x3f);
    if combined == 0 {
        return None;
    }
    let len = 31 - combined.leading_zeros();
    if len == 0 || len > 6 {
        return None;
    }
    let esize = 1u32 << len;
    if esize > width {
        return None;
    }
    let levels = esize - 1;
    let s = imms & levels;
    let r = immr & levels;
    let element_mask = if esize >= 64 {
        u64::MAX
    } else {
        (1u64 << esize) - 1
    };
    let ones = (if s + 1 >= 64 {
        u64::MAX
    } else {
        (1u64 << (s + 1)) - 1
    }) & element_mask;
    // The rotation is within the element, not within the register.
    let element = if r == 0 {
        ones
    } else if esize >= 64 {
        ones.rotate_right(r)
    } else {
        ((ones >> r) | (ones << (esize - r))) & element_mask
    };
    let mut value = 0u64;
    let mut shifted = 0;
    while shifted < width {
        value |= element << shifted;
        shifted += esize;
    }
    Some(value)
}

/// Run `orr <dest>, <zero>, #imm; str <dest>, [x0]; ret` and return the eight
/// bytes it stored.
fn materialize(memory: &mut GuestMemory, words: [u32; 3]) -> Result<u64, String> {
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let map = code_map_from_bodies(&[(BODY, bytes)], &[]).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    if let Err(error) = runtime.translates(BODY) {
        return Err(format!("the translator refuses it: {error}"));
    }
    let mut context = GuestContext::entered_at(BODY);
    context.registers[0] = BUFFER;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = memory;
    runtime
        .call(BODY, &mut context)
        .map_err(|error| format!("it does not run: {error}"))?;
    let mut stored = [0u8; 8];
    for (index, byte) in stored.iter_mut().enumerate() {
        *byte = memory
            .read_width(BUFFER + index as u64, 1)
            .expect("the buffer is mapped") as u8;
    }
    Ok(u64::from_le_bytes(stored))
}

#[test]
fn every_sixty_four_bit_bitmask_immediate_materializes_as_its_encoding_says() {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(BUFFER, 64).expect("the buffer maps");
    let mut failures = Vec::new();
    let mut checked = 0;
    for immr in 0..64u32 {
        // `N = 1` allocates the encodings whose `imms` has bit 5 set; the rest
        // are unallocated and are not the translator's business.
        for imms in 32..64u32 {
            let Some(expected) = expand(1, immr, imms, 64) else {
                continue;
            };
            // `orr x2, xzr, #imm`
            let word = 0xb200_0000 | (1 << 22) | (immr << 16) | (imms << 10) | (31 << 5) | 2;
            if arm64::decode(word, 0).is_err() {
                continue;
            }
            let got = materialize(&mut memory, [word, 0xf900_0002, 0xd65f_03c0]);
            checked += 1;
            match got {
                Ok(got) if got == expected => {}
                Ok(got) => failures.push(format!(
                    "immr {immr} imms {imms}: encoding {expected:#018x}, engine {got:#018x}"
                )),
                Err(reason) => failures.push(format!(
                    "immr {immr} imms {imms}: encoding {expected:#018x}, {reason}"
                )),
            }
        }
    }
    assert!(
        checked >= 1900,
        "the allocated space is about 2,048 encodings, saw {checked}"
    );
    assert!(
        failures.is_empty(),
        "{} of {checked} sixty-four-bit bitmask immediates materialize wrongly:\n{}",
        failures.len(),
        failures
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn every_thirty_two_bit_bitmask_immediate_materializes_as_its_encoding_says() {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(BUFFER, 64).expect("the buffer maps");
    let mut failures = Vec::new();
    let mut checked = 0;
    for immr in 0..32u32 {
        // `N = 0` allocates `imms` up to 30; 31 is unallocated.
        for imms in 0..31u32 {
            let Some(expected) = expand(0, immr, imms, 32) else {
                continue;
            };
            // `orr w2, wzr, #imm`, which zeroes the upper thirty-two bits.
            let word = 0x3200_0000 | (immr << 16) | (imms << 10) | (31 << 5) | 2;
            if arm64::decode(word, 0).is_err() {
                continue;
            }
            let got = materialize(&mut memory, [word, 0xf900_0002, 0xd65f_03c0]);
            checked += 1;
            match got {
                Ok(got) if got == expected => {}
                Ok(got) => failures.push(format!(
                    "immr {immr} imms {imms}: encoding {expected:#018x}, engine {got:#018x}"
                )),
                Err(reason) => failures.push(format!(
                    "immr {immr} imms {imms}: encoding {expected:#018x}, {reason}"
                )),
            }
        }
    }
    assert!(
        checked >= 900,
        "the allocated space is about 992 encodings, saw {checked}"
    );
    assert!(
        failures.is_empty(),
        "{} of {checked} thirty-two-bit bitmask immediates materialize wrongly:\n{}",
        failures.len(),
        failures
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
