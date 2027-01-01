//! `ADDHN`, `SUBHN`, `RADDHN` and `RSUBHN`: the three-different-length
//! narrowing add and subtract, at every arrangement the encoding defines.
//!
//! The expected bytes are the manual's loop, written out here rather than taken
//! from either backend: for each destination element, read one source element
//! from each operand at twice that width, add or subtract them, add
//! `1 << (element bits - 1)` when the form rounds, shift right by the
//! destination element width, and keep that many bits. The two backends have
//! agreed on a wrong answer before, so each test compares them with the manual
//! and not with each other.
//!
//! The words are built from the encoding's fields - `0 Q U 01110 size 1 Rm
//! opcode 00 Rn Rd` - and each test decodes its own word first, so a builder
//! that put a field where the decoder does not read it fails there rather than
//! as a wrong number of bytes later.

use translation_core::arm64::{Arm64Instruction, decode};
use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const OUT: u64 = 0x9000;

/// What the destination register holds before the instruction runs, so a form
/// that clears a half and a form that leaves it alone are told apart.
const BEFORE: u8 = 0x5a;

/// `0 Q U 01110 size 1 Rm opcode 00 Rn Rd`.
///
/// `opcode` is `0100` for the add forms and `0110` for the subtract forms; `U`
/// is the rounding bit, and `size` is the encoding's own field (0, 1, 2), whose
/// value 3 is reserved.
fn word(q: bool, u: bool, size: u32, rm: u32, opcode: u32, rn: u32, rd: u32) -> u32 {
    (u32::from(q) << 30)
        | (u32::from(u) << 29)
        | 0x0e00_0000
        | (size << 22)
        | (1 << 21)
        | (rm << 16)
        | (opcode << 12)
        | (rn << 5)
        | rd
}

const ADD: u32 = 0b0100;
const SUB: u32 = 0b0110;
const RET: u32 = 0xd65f_03c0;
/// `str q0, [x3]`, which is how the destination leaves the body.
const STORE: u32 = 0x3d80_0060;

fn body(word: u32) -> Vec<u8> {
    [word, STORE, RET]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

/// One arrangement of the instruction under test.
#[derive(Clone, Copy)]
struct Case {
    /// Destination element size in bytes; the source elements are twice this.
    size: usize,
    q: bool,
    subtract: bool,
    round: bool,
}

impl Case {
    fn word(self) -> u32 {
        word(
            self.q,
            self.round,
            (self.size as u32).trailing_zeros(),
            2,
            if self.subtract { SUB } else { ADD },
            1,
            0,
        )
    }

    fn name(self) -> String {
        let mnemonic = match (self.subtract, self.round) {
            (false, false) => "addhn",
            (false, true) => "raddhn",
            (true, false) => "subhn",
            (true, true) => "rsubhn",
        };
        let (narrow, wide) = match self.size {
            1 => ("b", "h"),
            2 => ("h", "s"),
            _ => ("s", "d"),
        };
        let lanes = 8 / self.size;
        let destinations = if self.q { lanes * 2 } else { lanes };
        let suffix = if self.q { "2" } else { "" };
        format!("{mnemonic}{suffix} v0.{destinations}{narrow}, v1.{lanes}{wide}, v2.{lanes}{wide}")
    }
}

/// Source bytes chosen so a lane taken from the wrong operand, a shift by the
/// wrong amount, a missing rounding constant and a truncated high half each
/// produce a different answer.
fn sources(size: usize) -> ([u8; 16], [u8; 16]) {
    let lanes: [[u64; 2]; 8] = [
        [0x0000_ffff, 0x0000_0001],
        [0x0000_8001, 0x0000_7fff],
        [0x0000_1234, 0x0000_0000],
        [0x0000_ff00, 0x0000_00ff],
        [0x1234_5678, 0x0000_0001],
        [0x0000_8000, 0x0000_8000],
        [0xffff_ffff, 0x0000_0001],
        [0x0000_0001, 0xffff_ffff],
    ];
    let mut left = [0u8; 16];
    let mut right = [0u8; 16];
    let element = size * 2;
    for (lane, pair) in lanes.iter().enumerate().take(8 / size) {
        let at = lane * element;
        let (a, b) = if size == 4 {
            // Two 64-bit elements: one pair that overflows 64 bits when added
            // and one that borrows through every bit when subtracted.
            if lane == 0 {
                (0xffff_ffff_ffff_ffff, 0x0000_0000_0000_0002)
            } else {
                (0x8000_0000_0000_0001, 0x7fff_ffff_ffff_ffff)
            }
        } else if size == 2 {
            // Four 32-bit elements, taken from the low half of the table.
            (pair[0] as u32 as u64, pair[1] as u32 as u64)
        } else {
            (pair[0] as u16 as u64, pair[1] as u16 as u64)
        };
        left[at..at + element].copy_from_slice(&a.to_le_bytes()[..element]);
        right[at..at + element].copy_from_slice(&b.to_le_bytes()[..element]);
    }
    (left, right)
}

/// The manual's loop: `result[e] = RShr(a + b, element bits, round)` truncated
/// to one element, written into the half `Q` selects.
fn expected(case: Case, left: [u8; 16], right: [u8; 16]) -> [u8; 16] {
    let element = case.size;
    let source = element * 2;
    let shift = (element * 8) as u32;
    let mask = (1u64 << shift) - 1;
    let mut out = [BEFORE; 16];
    if !case.q {
        out = [0u8; 16];
    }
    let base = if case.q { 8 } else { 0 };
    for lane in 0..(8 / element) {
        let at = lane * source;
        let mut a = 0u64;
        let mut b = 0u64;
        for byte in 0..source {
            a |= u64::from(left[at + byte]) << (byte * 8);
            b |= u64::from(right[at + byte]) << (byte * 8);
        }
        let mut sum = if case.subtract {
            a.wrapping_sub(b)
        } else {
            a.wrapping_add(b)
        };
        if case.round {
            sum = sum.wrapping_add(1u64 << (shift - 1));
        }
        let narrowed = (sum >> shift) & mask;
        let into = base + lane * element;
        out[into..into + element].copy_from_slice(&narrowed.to_le_bytes()[..element]);
    }
    out
}

fn sandbox(left: [u8; 16], right: [u8; 16]) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(OUT, 16).expect("the destination maps");
    memory.set_vector_register(1, left);
    memory.set_vector_register(2, right);
    memory.set_vector_register(0, [BEFORE; 16]);
    memory
}

fn collected(memory: &GuestMemory) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = memory.read_width(OUT + index as u64, 1).expect("mapped") as u8;
    }
    out
}

fn translated(word: u32, left: [u8; 16], right: [u8; 16]) -> [u8; 16] {
    let mut memory = sandbox(left, right);
    let mut map = CodeMap::new();
    map.insert(BODY, body(word)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[3] = OUT;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    runtime.call(BODY, &mut context).expect("the body returns");
    collected(&memory)
}

fn interpreted(word: u32, left: [u8; 16], right: [u8; 16]) -> [u8; 16] {
    let mut memory = sandbox(left, right);
    let plan = ReferenceInterpreter::compile_at(&body(word), BODY).expect("the body compiles");
    plan.execute_with_state([0, 0, 0, OUT, 0, 0], &mut memory, MAX_EXECUTION_STEPS)
        .expect("the interpreter runs the body");
    collected(&memory)
}

/// The operation the decoder read, so a word built in the wrong place fails here
/// rather than as a wrong number of bytes later.
fn decoded(word: u32) -> Arm64Instruction {
    decode(word, 0).expect("the word decodes")
}

#[test]
fn the_words_are_the_instructions_they_claim_to_be() {
    for case in cases() {
        match decoded(case.word()) {
            Arm64Instruction::NarrowArithmetic {
                rd,
                rn,
                rm,
                q,
                size,
                subtract,
                round,
            } => {
                assert_eq!((rd, rn, rm), (0, 1, 2), "{}: the registers", case.name());
                assert_eq!(q, case.q, "{}: the destination half", case.name());
                assert_eq!(
                    size as usize,
                    case.size,
                    "{}: the element width",
                    case.name()
                );
                assert_eq!(
                    subtract,
                    case.subtract,
                    "{}: add against subtract",
                    case.name()
                );
                assert_eq!(round, case.round, "{}: the rounding bit", case.name());
            }
            other => panic!("{}: decoded as {other:?}", case.name()),
        }
    }
}

fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for size in [1usize, 2, 4] {
        for q in [false, true] {
            for (subtract, round) in [(false, false), (false, true), (true, false), (true, true)] {
                cases.push(Case {
                    size,
                    q,
                    subtract,
                    round,
                });
            }
        }
    }
    cases
}

#[test]
fn every_arrangement_answers_the_manual() {
    for case in cases() {
        let (left, right) = sources(case.size);
        let want = expected(case, left, right);
        let word = case.word();
        assert_eq!(
            translated(word, left, right),
            want,
            "{}: the translator",
            case.name()
        );
        assert_eq!(
            interpreted(word, left, right),
            want,
            "{}: the interpreter",
            case.name()
        );
    }
}

/// The `2` form writes the upper half and leaves the lower one alone, while the
/// plain form writes the lower half and clears the upper one. The destination is
/// pre-filled, so a form that clears when it should preserve fails here.
#[test]
fn the_two_forms_touch_opposite_halves() {
    for size in [1usize, 2, 4] {
        let (left, right) = sources(size);
        let plain = Case {
            size,
            q: false,
            subtract: false,
            round: false,
        };
        let upper = Case { q: true, ..plain };
        let plain_out = translated(plain.word(), left, right);
        let upper_out = translated(upper.word(), left, right);
        assert_eq!(
            &plain_out[8..],
            &[0u8; 8][..],
            "{}: the plain form clears the upper half",
            plain.name()
        );
        assert_eq!(
            &upper_out[..8],
            &[BEFORE; 8][..],
            "{}: the `2` form leaves the lower half alone",
            upper.name()
        );
        assert_eq!(
            &plain_out[..8],
            &upper_out[8..],
            "{}: the two forms compute the same half",
            plain.name()
        );
    }
}

/// `size` 11 is a reserved row of the encoding, not a fourth width. A word that
/// carries it is refused by the decoder rather than read as an arrangement.
#[test]
fn the_reserved_element_size_is_refused() {
    let reserved = word(false, false, 0b11, 2, ADD, 1, 0);
    assert!(
        decode(reserved, 0).is_err(),
        "{reserved:#010x} carries the reserved `size` 11 and must not decode"
    );
    // The same row at the subtract opcode, so the refusal is the size and not
    // the mnemonic.
    assert!(
        decode(word(false, true, 0b11, 2, SUB, 1, 0), 0).is_err(),
        "the reserved size is refused for the subtract form too"
    );
}
