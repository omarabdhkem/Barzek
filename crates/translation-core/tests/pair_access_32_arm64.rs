//! The 32-bit integer pair: `stp`/`ldp w`, at every addressing mode.
//!
//! ARM Architecture Reference Manual, "Load/store register pair": `opc 101 V
//! 0 0 1 L imm7 Rt2 Rn Rt`, where `opc` 00 is the 32-bit form and 10 the 64-bit
//! one, the offset is `imm7` scaled by the access width (4 and 8), and `bits
//! 25:23` choose the addressing mode - 010 offset, 011 pre-index, 001
//! post-index, 000 the no-allocate pair. `opc` 01 is LDPSW, which sign-extends
//! two loaded words into 64-bit registers and has no store form.
//!
//! The run stopped on 0x293f4d14, `stp w20, w19, [x8, #-8]`, in a body the
//! translated run never enters: the decoder had the 64-bit form and nothing
//! else. Capstone confirms the word and each variant used below.
//!
//! Every fixture uses two different values in the pair, so a lowering that
//! swapped `Rt` and `Rt2` cannot pass, and it reads the neighbouring bytes back
//! so a store that wrote past its own slot cannot pass either.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;

/// The pair's base register points here, and the region is mapped around it so
/// the negative offsets in these fixtures land inside it.
const BASE: u64 = 0x2000;
const REGION: u64 = 0x1f00;
const REGION_SIZE: usize = 0x200;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// `movz Xd, #imm`.
const fn movz(rd: u32, imm: u16) -> u32 {
    0xd280_0000 | ((imm as u32) << 5) | rd
}

/// What a fixture left behind: the register file, the stack pointer, and the
/// guest memory image, so a test can assert on memory and not only registers.
struct Outcome {
    registers: [u64; 31],
    sp: u64,
    memory: Vec<u8>,
}

fn interpreted(code: &[u8], stack: u64, seed: &[(u64, u64, u64)]) -> Outcome {
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(REGION, REGION_SIZE).expect("a region");
    memory.set_stack_pointer(stack).expect("a stack pointer");
    for (address, value, width) in seed {
        memory
            .write_width(*address, *width, *value)
            .expect("seed a value");
    }
    let state = plan
        .execute_with_state([0; 6], &mut memory, MAX_STEPS)
        .expect("the interpreter runs the body");
    Outcome {
        registers: state.registers,
        sp: state.sp,
        memory: image(&memory),
    }
}

fn translated(code: &[u8], stack: u64, seed: &[(u64, u64, u64)]) -> Outcome {
    let backend = TranslatorBackend::new();
    let block = backend
        .translate_with_options(
            &TranslationRequest {
                code,
                guest_address: GUEST_ADDRESS,
            },
            Options::default(),
        )
        .expect("the translator accepts the body");
    let machine_code = block.code().expect("the translator emitted code");
    let executable = ExecutableCode::from_code(machine_code).expect("seal the code");
    let mut memory = GuestMemory::new().expect("guest memory");
    memory.map_zeroed(REGION, REGION_SIZE).expect("a region");
    memory.set_stack_pointer(stack).expect("a stack pointer");
    for (address, value, width) in seed {
        memory
            .write_width(*address, *width, *value)
            .expect("seed a value");
    }
    let mut context = GuestContext::entered_at(GUEST_ADDRESS);
    context.registers = [0u64; 31];
    context.sp = stack;
    context.flags = 0;
    context.thread_pointer = 0;
    context.exception = 0;
    context.exception_pc = 0;
    context.fault_address = 0;
    context.fault_address_valid = 0;
    context.fault = 0;
    context.steps = translation_core::MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
        // SAFETY: the emitted block follows this signature and keeps every guest
        // value inside its own frame.
        std::mem::transmute(executable.as_ptr())
    };
    let result = entry(0, 0, 0, 0, 0, 0, &mut context);
    assert_eq!(context.fault, 0, "the block reported a fault");
    let mut registers = context.registers;
    registers[0] = result;
    let memory = unsafe {
        // SAFETY: the context borrows the sandbox for the length of the call,
        // and the borrow ends here, before the image is read.
        &*context.memory
    };
    Outcome {
        registers,
        sp: context.sp,
        memory: image(memory),
    }
}

/// The mapped region's bytes, so a test can assert the whole neighbourhood of
/// the slot a store wrote rather than only the slot.
fn image(memory: &GuestMemory) -> Vec<u8> {
    memory
        .regions()
        .find(|(base, _)| *base == REGION)
        .map(|(_, bytes)| bytes.to_vec())
        .expect("the fixture's region is mapped")
}

fn at(memory: &[u8], address: u64, width: usize) -> u64 {
    let start = (address - REGION) as usize;
    let mut value = 0u64;
    for index in 0..width {
        value |= u64::from(memory[start + index]) << (8 * index);
    }
    value
}

/// A stack pointer that is not zero, so nothing here can pass by accident.
fn stack() -> u64 {
    let memory = GuestMemory::new().expect("guest memory");
    let stack = memory.stack_pointer();
    assert_ne!(stack, 0);
    stack
}

/// Run the fixture in both backends and require the whole outcome to agree.
fn run(words: &[u32], seed: &[(u64, u64, u64)]) -> Outcome {
    let mut body = vec![movz(8, BASE as u16), movz(20, 0x1111), movz(19, 0x2222)];
    body.extend_from_slice(words);
    body.push(0xd65f_03c0); // ret
    let code = bytes(&body);
    let stack = stack();
    let translated = translated(&code, stack, seed);
    let interpreted = interpreted(&code, stack, seed);
    assert_eq!(
        translated.registers, interpreted.registers,
        "the register file must agree between the backends"
    );
    assert_eq!(
        translated.memory, interpreted.memory,
        "the memory image must agree between the backends"
    );
    assert_eq!(translated.sp, interpreted.sp, "and the stack pointer");
    translated
}

#[test]
fn a_32_bit_pair_store_writes_both_words_at_their_own_offsets() {
    // 0x293f4d14 is `stp w20, w19, [x8, #-8]`: the first word at x8 - 8 and the
    // second at x8 - 4, four bytes apart and not eight. x20 holds 0x1111 and x19
    // holds 0x2222, so a swapped pair is visible.
    let outcome = run(&[0x293f_4d14], &[]);
    assert_eq!(at(&outcome.memory, BASE - 8, 4), 0x1111, "Rt at -8");
    assert_eq!(at(&outcome.memory, BASE - 4, 4), 0x2222, "Rt2 at -4");
    assert_eq!(
        at(&outcome.memory, BASE, 4),
        0,
        "the base slot is untouched"
    );
    assert_eq!(
        at(&outcome.memory, BASE - 12, 4),
        0,
        "the word before the pair is untouched"
    );
    assert_eq!(
        outcome.registers[8], BASE,
        "a signed offset does not write back"
    );
}

#[test]
fn a_32_bit_pair_load_zero_extends_both_words() {
    // 0x297f4d14 is `ldp w20, w19, [x8, #-8]`. Both words have their top bit
    // set, so a sign-extending load is visible: the register must hold
    // 0x00000000deadbeef and not 0xffffffffdeadbeef.
    let outcome = run(
        &[0x297f_4d14],
        &[(BASE - 8, 0xdead_beef, 4), (BASE - 4, 0xffff_ffff, 4)],
    );
    assert_eq!(
        outcome.registers[20], 0xdead_beef,
        "the first word, zero-extended"
    );
    assert_eq!(
        outcome.registers[19], 0xffff_ffff,
        "the second word, zero-extended"
    );
    assert_eq!(outcome.registers[8], BASE, "a load does not write back");
}

#[test]
fn a_32_bit_pre_indexed_pair_moves_the_base_by_the_scaled_offset() {
    // 0x29bf4d14 is `stp w20, w19, [x8, #-8]!`: the offset is applied before
    // the access and written back, so x8 becomes x8 - 8.
    let outcome = run(&[0x29bf_4d14], &[]);
    assert_eq!(at(&outcome.memory, BASE - 8, 4), 0x1111);
    assert_eq!(at(&outcome.memory, BASE - 4, 4), 0x2222);
    assert_eq!(
        outcome.registers[8],
        BASE - 8,
        "the base moved by the offset"
    );
}

#[test]
fn a_32_bit_post_indexed_pair_loads_then_moves_the_base() {
    // 0x28ff4d14 is `ldp w20, w19, [x8], #-8`: the access is at the base as it
    // stood, and the writeback happens afterwards.
    let outcome = run(&[0x28ff_4d14], &[(BASE, 1, 4), (BASE + 4, 2, 4)]);
    assert_eq!(outcome.registers[20], 1, "loaded from the base");
    assert_eq!(outcome.registers[19], 2, "loaded from base + 4");
    assert_eq!(outcome.registers[8], BASE - 8, "and then the base moved");
}

#[test]
fn the_64_bit_pair_still_stores_eight_bytes_each() {
    // 0xa93f4d14 is `stp x20, x19, [x8, #-0x10]`: the 64-bit form, which the
    // decoder already carried. It is here so the width change cannot have moved
    // it: the second register lands sixteen bytes after the first, not four.
    let outcome = run(&[0xa93f_4d14], &[]);
    assert_eq!(at(&outcome.memory, BASE - 0x10, 8), 0x1111);
    assert_eq!(at(&outcome.memory, BASE - 8, 8), 0x2222);
}

#[test]
fn the_forms_this_change_does_not_cover_are_still_refused() {
    // 0x283f4d14 is `stnp w20, w19, [x8, #-8]`, the no-allocate pair. Capstone
    // reads it; the decoder refuses it, which is honest until something needs it.
    //
    // 0x697f4d14, `ldpsw x20, x19, [x8, #-8]`, was in this list and is not any
    // more. This test is named for the change that added the four- and eight-byte
    // pair forms, and that change did not cover `ldpsw` - `b2d76f8` did, because
    // `busybox ls -l` reaches the form at 0x428db0. So the case moved to the
    // covered set instead of being deleted: the opcodes still refused and the one
    // now covered stay distinguishable, and the sentence above is what says the
    // difference was a premise expiring rather than a check being relaxed.
    assert!(
        translation_core::arm64::decode(0x283f_4d14u32, 0).is_err(),
        "stnp (0x283f4d14) must stay refused"
    );
    assert!(
        matches!(
            translation_core::arm64::decode(0x697f_4d14, 0),
            Ok(
                translation_core::arm64::Arm64Instruction::LoadStorePairSigned {
                    rt: 20,
                    rt2: 19,
                    rn: 8,
                    offset: -8,
                    ..
                }
            )
        ),
        "ldpsw (0x697f4d14) decodes as the signed pair, covered by b2d76f8"
    );
}
