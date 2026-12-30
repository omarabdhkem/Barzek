//! `BFM`, the insert form of the bitfield family, on both backends and both
//! widths.
//!
//! The interpreter is not a reference here: it computed the same wrong mask as
//! the translator until this commit, so a differential comparison alone would
//! have been satisfied by two copies of the same mistake. Every expected value
//! below is worked out from the architecture's rule instead - the field is the
//! source's low `width` bits placed at bit `immr`, wrapping round the top of the
//! register when it runs off the end, and the destination keeps every bit the
//! field does not cover - and the whole register file is still compared against
//! the interpreter so the two paths cannot drift apart again.

use translation_core::{
    ExecutableCode, GuestContext, GuestMemory, InterpreterBackend, Options, TranslationBackend,
    TranslationRequest, TranslatorBackend,
};

const GUEST_ADDRESS: u64 = 0x1000;
const MAX_STEPS: usize = 1_000_000;

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// `BFM <Wd|Xd>, <Wn|Xn>, #immr, #imms`: `sf` in bit 31, opc 01, N = sf.
///
/// The two aliases are decided by the fields, not by a bit: `imms >= immr` is
/// `BFXIL` (field to bit 0, mask is the field's ones) and `imms < immr` is
/// `BFI` (field to bit `datasize - immr`, mask is the ones rotated right by
/// `immr`). Capstone agrees on both, which is how the aliases here were checked.
const fn bfm(wide: bool, immr: u8, imms: u8, rn: u8, rd: u8) -> u32 {
    let sf = wide as u32;
    (sf << 31)
        | (0b01 << 29)
        | 0x1300_0000
        | (sf << 22)
        | ((immr as u32) << 16)
        | ((imms as u32) << 10)
        | ((rn as u32) << 5)
        | rd as u32
}

/// `BFI <Xd>, <Xn>, #lsb, #width`: `immr = (-lsb) mod datasize`, `imms = width - 1`.
const fn bfi(wide: bool, lsb: u8, width: u8, rn: u8, rd: u8) -> u32 {
    let datasize: u32 = if wide { 64 } else { 32 };
    let immr = ((datasize - lsb as u32) % datasize) as u8;
    bfm(wide, immr, width - 1, rn, rd)
}

/// `BFXIL <Xd>, <Xn>, #lsb, #width`: `immr = lsb`, `imms = width - 1`.
const fn bfxil(wide: bool, lsb: u8, width: u8, rn: u8, rd: u8) -> u32 {
    bfm(wide, lsb, lsb + width - 1, rn, rd)
}

fn interpreted(code: &[u8], arguments: [u64; 6]) -> ([u64; 31], u8) {
    let backend = InterpreterBackend::new();
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .expect("the interpreter accepts the body");
    let plan = block.execution_plan().expect("the interpreter has a plan");
    let mut memory = GuestMemory::new().expect("guest memory");
    let state = plan
        .execute_with_state(arguments, &mut memory, MAX_STEPS)
        .expect("the interpreter runs the body");
    let flags = u8::from(state.flags.n) << 3
        | u8::from(state.flags.z) << 2
        | u8::from(state.flags.c) << 1
        | u8::from(state.flags.v);
    (state.registers, flags)
}

fn translated(code: &[u8], arguments: [u64; 6]) -> ([u64; 31], u8) {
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
    let mut context = GuestContext::entered_at(GUEST_ADDRESS);
    context.registers = [0u64; 31];
    context.sp = memory.stack_pointer();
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
    let result = entry(
        arguments[0],
        arguments[1],
        arguments[2],
        arguments[3],
        arguments[4],
        arguments[5],
        &mut context,
    );
    assert_eq!(context.fault, 0, "the block reported a fault");
    let mut registers = context.registers;
    registers[0] = result;
    (registers, (context.flags & 0xff) as u8)
}

/// Run one case through both backends, require the whole register file and the
/// flags to agree, and then require the destination to be the value the
/// architecture specifies.
fn check(name: &str, word: u32, destination: u64, source: u64, expected: u64) {
    let code = bytes(&[word, 0xd65f_03c0]);
    let arguments = [destination, source, 0, 0, 0, 0];
    let (interpreted_registers, interpreted_flags) = interpreted(&code, arguments);
    let (translated_registers, translated_flags) = translated(&code, arguments);
    assert_eq!(
        translated_registers, interpreted_registers,
        "{name}: the whole register file must match the interpreter"
    );
    assert_eq!(
        translated_flags, interpreted_flags,
        "{name}: the flags must match the interpreter"
    );
    assert_eq!(
        translated_registers[0], expected,
        "{name}: X0 after the insert"
    );
}

#[test]
fn one_bit_insert_at_bit_51_keeps_the_destination() {
    // The shape the image run hit: immr 51, imms 51 is a one-bit field at bit
    // 51. Into a destination of all ones with a zero source it clears bit 51 and
    // nothing else; into a zero destination with a one source it sets bit 51.
    let word = bfi(true, 51, 1, 1, 0);
    check(
        "all ones, zero source",
        word,
        u64::MAX,
        0,
        0xfff7_ffff_ffff_ffff,
    );
    check(
        "zero destination, one source",
        word,
        0,
        1,
        0x0008_0000_0000_0000,
    );
    check("all ones, one source", word, u64::MAX, 1, u64::MAX);
}

#[test]
fn insert_at_bit_zero() {
    let word = bfi(true, 0, 1, 1, 0);
    check(
        "all ones, zero source",
        word,
        u64::MAX,
        0,
        0xffff_ffff_ffff_fffe,
    );
    check("zero destination, one source", word, 0, 1, 1);
}

#[test]
fn insert_at_bit_63() {
    let word = bfi(true, 63, 1, 1, 0);
    check(
        "zero destination, one source",
        word,
        0,
        1,
        0x8000_0000_0000_0000,
    );
    check(
        "all ones, zero source",
        word,
        u64::MAX,
        0,
        0x7fff_ffff_ffff_ffff,
    );
}

#[test]
fn a_multi_bit_field_keeps_the_bits_around_it() {
    // A three-bit field at bit 3: mask 0b111000.
    let word = bfi(true, 3, 3, 1, 0);
    check(
        "field of ones into a zero destination",
        word,
        0,
        0b111,
        0b111000,
    );
    check(
        "field of zeroes into all ones",
        word,
        u64::MAX,
        0,
        0xffff_ffff_ffff_ffc7,
    );
}

#[test]
fn bfxil_puts_the_field_at_bit_zero_and_keeps_the_bits_above_it() {
    // `imms < immr` is the other alias: BFXIL takes `width` bits of the source
    // starting at `immr` and puts them at bit 0, keeping everything above them
    // in the destination. #lsb 27, #width 5 is immr 27, imms 4.
    let word = bfxil(true, 27, 5, 1, 0);
    // Source 0x5f31481b: bits 31:27 are 0b01011, and the destination keeps
    // every bit above bit 4.
    check(
        "five bits down to the bottom",
        word,
        0x5f31_481b,
        0x5f31_481b,
        0x5f31_480b,
    );
    check(
        "all ones destination keeps its top bits",
        word,
        u64::MAX,
        0,
        0xffff_ffff_ffff_ffe0,
    );
}

#[test]
fn a_wide_field_crossing_the_middle_of_the_register() {
    // The image run's own word: immr 52, imms 51 is BFI #12, #52 - a fifty-two
    // bit field starting at bit 12, which is the shape a rotated mask is easiest
    // to get wrong because the field neither starts at 0 nor reaches the top.
    let word = bfi(true, 12, 52, 1, 0);
    check("one source bit lands at bit 12", word, 0, 1, 0x1000);
    check(
        "all ones destination keeps only the twelve bits below the field",
        word,
        u64::MAX,
        0,
        0x0000_0000_0000_0fff,
    );
}

#[test]
fn the_32_bit_forms_clear_the_upper_half() {
    // Both operands carry garbage above bit 31: the insert works on the low
    // words and the result's upper half is zero afterwards.
    let word = bfi(false, 3, 3, 1, 0);
    check(
        "field of ones into a dirty zero destination",
        word,
        0xffff_ffff_0000_0000,
        0xffff_ffff_0000_0007,
        0b111000,
    );
    check(
        "field of zeroes into a dirty all-ones destination",
        word,
        0xffff_ffff_ffff_ffff,
        0xffff_ffff_0000_0000,
        0x0000_0000_ffff_ffc7,
    );
}

#[test]
fn the_runs_word_decodes_as_an_insert() {
    // 0xb374cf43 is the word at alloc_slot+0x458: sf 1, opc 01, N 1, immr 52,
    // imms 51, Rn 26, Rd 3. Because `imms < immr` this is the wrapping form: a
    // 52-bit field at bit 52 that continues at bit 0. That is the case a shift
    // gets wrong and a rotate gets right, and it is the word the run stopped
    // on.
    let instruction = translation_core::arm64::decode(0xb374_cf43, 0).expect("decodes");
    match instruction {
        translation_core::arm64::Arm64Instruction::Bitfield {
            rd,
            rn,
            immr,
            imms,
            op,
            wide,
        } => {
            assert_eq!((rd, rn), (3, 26), "registers");
            assert_eq!((immr, imms), (52, 51), "field");
            assert_eq!(op, translation_core::arm64::BitfieldOperation::Insert);
            assert!(wide, "64-bit");
        }
        other => panic!("0xb374cf43 decoded as {other:?}, not a bitfield"),
    }
}

/// `UBFM <Wd|Xd>, <Wn|Xn>, #immr, #imms`: `opc` is 10 where `BFM`'s is 01.
const fn ubfm(wide: bool, immr: u8, imms: u8, rn: u8, rd: u8) -> u32 {
    let sf = wide as u32;
    (sf << 31)
        | (0b10 << 29)
        | 0x1300_0000
        | (sf << 22)
        | ((immr as u32) << 16)
        | ((imms as u32) << 10)
        | ((rn as u32) << 5)
        | rd as u32
}

/// `LSL <Wd|Xd>, <Wn|Xn>, #shift` in the unsigned bitfield form, which is
/// `UBFM` with `immr = datasize - shift` and `imms = width - 1`. Here the field
/// lands at `datasize - immr`, exactly as `BFI`'s does, so the mask is the ones
/// rotated right by `immr` - the same placement rule, in the unsigned family.
///
/// glibc's `__drand48_iterate` builds its 48-bit state with this alias:
/// `ubfm w3, w3, #16, #15` puts the second of the three shorts at bit 16. With
/// the field masked to its own low bits instead of to the rotated ones the
/// middle short is lost, and the state is 0x1234_0000_9abc where it should be
/// 0x1234_5678_9abc - a wrong number rather than a fault, which is why it took
/// running a real library function to find.
#[test]
fn the_unsigned_bitfield_lsl_alias_places_its_field_above_bit_zero() {
    // `lsl w0, w1, #16`.
    check(
        "lsl w0, w1, #16",
        ubfm(false, 16, 15, 1, 0),
        0,
        0x5678,
        0x5678_0000,
    );
    // `lsl x0, x1, #16` in the 64-bit form: `imms = 63 - shift`, so the field
    // is 48 bits wide and the whole source survives the shift.
    check(
        "lsl x0, x1, #16",
        ubfm(true, 48, 47, 1, 0),
        0,
        0x1234_5678,
        0x1234_5678_0000,
    );
    // And the `lsr` alias, which is the `imms >= immr` side, still extracts.
    check(
        "lsr w0, w1, #16",
        ubfm(false, 16, 31, 1, 0),
        0,
        0x1234_5678,
        0x1234,
    );
}
