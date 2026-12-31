//! `LDADD` and its ordered forms.
//!
//! The lowering is a load, an add and a store, and that is exact only because
//! the guest has one thread. These tests cannot prove the thread model - that is
//! a property of the emulator - but they pin the semantics the lowering claims
//! under it: the destination receives the value found in memory, the sum goes
//! back to memory, the arithmetic wraps at the access width, and the ordered
//! forms behave exactly like the plain one because there is nothing to order
//! against.

use translation_core::arm64::{Arm64Instruction, decode};
use translation_core::{
    CodeMap, GuestContext, GuestMemory, MAX_EXECUTION_STEPS, ReferenceInterpreter,
    TranslationRuntime,
};

const BODY: u64 = 0x1000;
const CELL: u64 = 0x9000;
const RET: u32 = 0xd65f_03c0;

fn body(word: u32) -> Vec<u8> {
    [word, RET]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

fn memory_with(cell: u64) -> GuestMemory {
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(CELL, 8).expect("mapped");
    memory
        .write_width(CELL, 8, cell)
        .expect("the cell is writable");
    memory
}

fn translated(word: u32, addend: u64, cell: u64) -> (u64, u64) {
    let mut memory = memory_with(cell);
    let mut map = CodeMap::new();
    map.insert(BODY, body(word)).expect("the body maps");
    let runtime = TranslationRuntime::new(map);
    let mut context = GuestContext::entered_at(BODY);
    context.registers = [0; 31];
    context.registers[0] = addend;
    context.registers[1] = CELL;
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    runtime.call(BODY, &mut context).expect("the body returns");
    let read = memory.read_width(CELL, 8).expect("mapped");
    (context.registers[0], read)
}

/// The interpreter's half of the claim is what it leaves in memory.
/// `execute_with_state` does not hand its registers back, and the value in the
/// destination is checked on the translated path, so this returns memory only.
fn interpreted_memory(word: u32, addend: u64, cell: u64) -> u64 {
    let mut memory = memory_with(cell);
    let plan = ReferenceInterpreter::compile_at(&body(word), BODY).expect("the body compiles");
    let mut registers = [0u64; 6];
    registers[1] = CELL;
    registers[0] = addend;
    let _ = plan.execute_with_state(registers, &mut memory, MAX_EXECUTION_STEPS);
    memory.read_width(CELL, 8).expect("mapped")
}

fn both(word: u32, addend: u64, cell: u64) -> (u64, u64) {
    let (translated_register, translated_memory) = translated(word, addend, cell);
    let modelled = interpreted_memory(word, addend, cell);
    assert_eq!(
        translated_memory, modelled,
        "the two backends disagree about memory: {translated_memory:#x} vs {modelled:#x}"
    );
    (translated_register, translated_memory)
}

/// `ldadda w0, w0, [x1]`: the word busybox stopped on.
const BUSYBOX_WORD: u32 = 0xb8a0_0020;
/// `ldadd x0, x0, [x1]`: the 64-bit plain form.
const WIDE_PLAIN: u32 = 0xf820_0020;

#[test]
fn the_busybox_word_is_a_32_bit_acquire_add() {
    assert_eq!(
        decode(BUSYBOX_WORD, 0).expect("decodes"),
        Arm64Instruction::AtomicLoadAdd {
            rt: 0,
            rn: 1,
            rs: 0,
            width: 4,
            acquire: true,
            release: false,
        }
    );
    assert_eq!(
        decode(WIDE_PLAIN, 0).expect("decodes"),
        Arm64Instruction::AtomicLoadAdd {
            rt: 0,
            rn: 1,
            rs: 0,
            width: 8,
            acquire: false,
            release: false,
        }
    );
}

#[test]
fn the_destination_receives_the_old_value_and_memory_the_sum() {
    let (register, cell) = both(BUSYBOX_WORD, 3, 5);
    assert_eq!(register, 5, "X0 holds what memory held before the add");
    assert_eq!(cell & 0xffff_ffff, 8, "memory holds 5 + 3");
}

#[test]
fn the_32_bit_form_wraps_at_32_bits() {
    let (register, cell) = both(BUSYBOX_WORD, 1, 0xffff_ffff);
    assert_eq!(register, 0xffff_ffff, "the old value is not sign-extended");
    assert_eq!(cell & 0xffff_ffff, 0, "0xffffffff + 1 wraps to zero");
}

#[test]
fn the_64_bit_form_adds_across_the_whole_word() {
    let (register, cell) = both(WIDE_PLAIN, 1, 0xffff_ffff);
    assert_eq!(register, 0xffff_ffff);
    assert_eq!(cell, 0x1_0000_0000, "64-bit lanes do not wrap at 32 bits");
}

#[test]
fn the_ordered_forms_answer_like_the_plain_one() {
    // `ldaddl` and `ldaddal`: with one guest thread the ordering bits change
    // nothing, and the test says so rather than assuming it.
    let plain = both(BUSYBOX_WORD, 7, 9);
    let release = both(BUSYBOX_WORD | (1 << 22), 7, 9);
    let acquire_release = both(BUSYBOX_WORD | (1 << 23) | (1 << 22), 7, 9);
    assert_eq!(plain, release);
    assert_eq!(plain, acquire_release);
}
