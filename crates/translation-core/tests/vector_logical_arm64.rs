//! The logical three-same operations, by result rather than by name.
//!
//! The decoder keyed this group on `(u, opcode)` and the architecture keys it on
//! `(u, opcode, size)`: for the logical opcodes the size field is part of the
//! operation selector, so size 00 with U=0 is AND, size 00 with U=1 is EOR, size
//! 01 with U=0 is BIC and size 10 with U=0 is ORR. Keying on two of the three
//! made size 00 AND decode as EOR - a plausible, wrong instruction that the
//! lowering then executed, because the operation it landed on existed.
//!
//! These words were built from the encoding's fields and checked against an
//! independent disassembler:
//!
//!     4e211c02  and v2.16b, v0.16b, v1.16b     6e211c02  eor v2.16b, v0.16b, v1.16b
//!
//! The inputs are chosen so AND and EOR differ in every lane: 0xab & 0x0f is
//! 0x0b and 0xab ^ 0x0f is 0xa4. A fixture with a zero operand would give the
//! same answer for both and would pass whichever operation the decoder picked.

use translation_core::{GuestMemory, InterpreterBackend, TranslationBackend, TranslationRequest};

const GUEST_ADDRESS: u64 = 0x1000;
const AND: u32 = 0x4e21_1c02;
const EOR: u32 = 0x6e21_1c02;
const RET: u32 = 0xd65f_03c0;

fn run(word: u32) -> [u8; 16] {
    let words = [word, RET];
    let code: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code: &code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = GuestMemory::new().expect("guest memory");
    memory
        .map_region(0x8000, vec![0; 16])
        .expect("scratch region");
    memory.set_vector_register(0, [0xab; 16]);
    memory.set_vector_register(1, [0x0f; 16]);
    plan.execute_with_state([0, 0, 0, 0, 0, 0], &mut memory, 100)
        .expect("the interpreter runs the body");
    memory.vector_register(2)
}

#[test]
fn and_and_eor_differ_in_every_lane() {
    assert_eq!(run(AND), [0x0b; 16], "0xab & 0x0f is 0x0b in every lane");
    assert_eq!(run(EOR), [0xa4; 16], "0xab ^ 0x0f is 0xa4 in every lane");
}
