//! Randomized differential oracle (M4b).
//!
//! Hand-written fixtures catch wrong-instruction bugs by luck: both decoder
//! bugs found at v0.8 were found because a fixture happened to name the case.
//! This harness generates instruction sequences instead, so that class of bug
//! is found systematically rather than by a fixture author's luck.
//!
//! Every generated sequence runs through the reference interpreter and through
//! the x86_64 translator, and the two must agree on the return value, the whole
//! register file, `SP`, `NZCV` and the final guest memory image. The sequences
//! can also be written in the format `scripts/oracle-harness.py` reads, so the
//! same words can be adjudicated by qemu-aarch64, which knows nothing about
//! either backend.
//!
//! The generator is seeded from the sequence index, so a failure names the seed
//! that reproduces it, and the run is bounded: `SEQUENCES` sequences, each with
//! a bounded body length. Nothing here is random across runs.

use translation_core::{
    ExecutableCode, ExecutionState, GuestContext, GuestMemory, InterpreterBackend, Nzcv,
    TranslationBackend, TranslationError, TranslationRequest, TranslatorBackend,
};

/// Where the body is linked. Must match the differential fixture harness.
const GUEST_ADDRESS: u64 = 0x100_000;
/// Where the generated data region lives: 256 bytes, eight-byte aligned.
const DATA_ADDRESS: u64 = 0x200_000;
const DATA_SIZE: usize = 256;
const MAX_STEPS: usize = 100_000;
/// Sequences per run. Bounded so the CI job stays predictable.
const SEQUENCES: usize = 256;
/// Base seed. Fixed, so the corpus is the same on every run and on every
/// machine; the per-sequence seed is derived from it.
const SEED: u64 = 0x0005_EED0_FA64_0000;

/// Register that holds the data base. Never written by generated code, so every
/// memory access in a sequence addresses the mapped region.
const DATA_BASE: u32 = 20;
/// Dedicated index register for the register-offset forms. It only ever holds
/// an element index, so a branch that skips its setup still leaves an address
/// inside the data region.
const INDEX: u32 = 19;
/// Registers the generator may write: x0..x9 are the working set.
const WORKING: [u32; 10] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];

/// xorshift64*, seeded per sequence.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }

    fn pick<T: Copy>(&mut self, choices: &[T]) -> T {
        choices[self.below(choices.len() as u64) as usize]
    }

    fn register(&mut self) -> u32 {
        self.pick(&WORKING)
    }
}

// Encodings. Each constant is the base word for one instruction form with all
// variable fields zeroed; the helpers below fill the fields in. Every form here
// is one the differential fixtures already exercise, so the bit layout is the
// one the decoder is already tested against.

const MOVZ: u32 = 0xD280_0000;
const MOVK: u32 = 0xF280_0000;
const ADD_IMMEDIATE: u32 = 0x9100_0000;
const SUB_IMMEDIATE: u32 = 0xD100_0000;
const ADDS_IMMEDIATE: u32 = 0xB100_0000;
const SUBS_IMMEDIATE: u32 = 0xF100_0000;
const ADD_REGISTER: u32 = 0x8B00_0000;
const SUB_REGISTER: u32 = 0xCB00_0000;
const AND_REGISTER: u32 = 0x8A00_0000;
const ORR_REGISTER: u32 = 0xAA00_0000;
const EOR_REGISTER: u32 = 0xCA00_0000;
const LSLV: u32 = 0x9AC0_2000;
const LSRV: u32 = 0x9AC0_2400;
const MUL: u32 = 0x9B00_7C00;
const MADD: u32 = 0x9B00_0000;
const UMULH: u32 = 0x9BC0_7C00;
const MOV_XZR: u32 = 0xAA1F_03E0;
const LDR_X: u32 = 0xF940_0000;
const STR_X: u32 = 0xF900_0000;
const LDR_W: u32 = 0xB940_0000;
const STR_W: u32 = 0xB900_0000;
const LDRB: u32 = 0x3940_0000;
const STRB: u32 = 0x3900_0000;
const LDRH: u32 = 0x7940_0000;
const STRH: u32 = 0x7900_0000;
/// Register-offset forms: `op2` is 0b10 in bits 11..=10, `option` and `S` in
/// bits 15..=12.
const LDR_X_REGISTER: u32 = 0xF860_0800;
const STR_X_REGISTER: u32 = 0xF820_0800;
const LDRSW_REGISTER: u32 = 0xB8A0_0800;
const RET: u32 = 0xD65F_03C0;

fn rd(word: u32, register: u32) -> u32 {
    word | register
}

fn rn(word: u32, register: u32) -> u32 {
    word | (register << 5)
}

fn rm(word: u32, register: u32) -> u32 {
    word | (register << 16)
}

fn ra(word: u32, register: u32) -> u32 {
    word | (register << 10)
}

fn imm16(word: u32, value: u32) -> u32 {
    word | ((value & 0xFFFF) << 5)
}

fn imm12(word: u32, value: u32) -> u32 {
    word | ((value & 0xFFF) << 10)
}

/// `movz xD, #imm16 {, lsl #shift}`, shift one of 0, 16, 32, 48.
fn movz(register: u32, value: u16, shift: u32) -> u32 {
    imm16(rd(MOVZ | ((shift / 16) << 21), register), u32::from(value))
}

/// `movk xD, #imm16, lsl #shift`, shift one of 0, 16, 32, 48.
fn movk(register: u32, value: u16, shift: u32) -> u32 {
    imm16(rd(MOVK | ((shift / 16) << 21), register), u32::from(value))
}

/// An unsigned-offset load or store, `imm` a multiple of the access size.
fn unsigned_offset(base: u32, target: u32, imm: u32) -> u32 {
    rd(rn(base, DATA_BASE), target) | (imm << 10)
}

/// A register-offset load or store. `option` is the extend applied to the index
/// register: 0b011 is `lsl #scale` on the 64-bit index, 0b010 `uxtw #scale`,
/// 0b110 `sxtw #scale`. `scale` is 0 or 1.
fn register_offset(base: u32, target: u32, index: u32, option: u32, scale: u32) -> u32 {
    rm(rd(rn(base, DATA_BASE), target), index) | (option << 13) | (scale << 12)
}

/// A generated program: the words, the argument registers, and the data region.
struct Sequence {
    seed: u64,
    words: Vec<u32>,
    arguments: [u64; 6],
    memory: GuestMemory,
}

impl Sequence {
    fn label(&self) -> String {
        format!("seed {:#018x}", self.seed)
    }

    fn code(&self) -> Vec<u8> {
        self.words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect()
    }
}

/// A branch whose target is only known once the body is complete.
struct Patch {
    index: usize,
    target: usize,
    kind: BranchKind,
}

#[derive(Clone, Copy)]
enum BranchKind {
    Always,
    Condition(u32),
    CompareAndBranchZero(u32, bool),
}

fn generate(seed: u64) -> Sequence {
    let mut rng = Rng::new(seed);
    let mut memory = GuestMemory::new().unwrap();
    let mut data = Vec::with_capacity(DATA_SIZE);
    for _ in 0..DATA_SIZE / 8 {
        data.extend_from_slice(&rng.next_u64().to_le_bytes());
    }
    memory.map_region(DATA_ADDRESS, data).unwrap();
    let arguments = [
        rng.next_u64(),
        rng.next_u64(),
        rng.next_u64(),
        rng.next_u64(),
        rng.next_u64(),
        rng.next_u64(),
    ];

    let body_length = 8 + rng.below(7) as usize;
    let mut body: Vec<u32> = Vec::with_capacity(body_length);
    let mut patches: Vec<Patch> = Vec::new();
    while body.len() < body_length {
        let choice = rng.below(100);
        match choice {
            // movz / movk: constants, including the high halves.
            0..=9 => {
                let register = rng.register();
                let value = rng.next_u64() as u16;
                let shift = rng.pick(&[0, 16, 32, 48]);
                body.push(if rng.below(3) == 0 {
                    movk(register, value, shift)
                } else {
                    movz(register, value, shift)
                });
            }
            // Immediate arithmetic, including the flag-setting forms.
            10..=19 => {
                let register = rng.register();
                let source = rng.register();
                let value = (rng.below(4096)) as u32;
                let shifted = rng.below(4) == 0;
                let word = match rng.below(4) {
                    0 => ADD_IMMEDIATE,
                    1 => SUB_IMMEDIATE,
                    2 => ADDS_IMMEDIATE,
                    _ => SUBS_IMMEDIATE,
                } | if shifted { 1 << 22 } else { 0 };
                body.push(imm12(rd(rn(word, source), register), value));
            }
            // Register arithmetic.
            20..=29 => {
                let register = rng.register();
                let left = rng.register();
                let right = rng.register();
                let word = match rng.below(4) {
                    0 => ADD_REGISTER,
                    1 => SUB_REGISTER,
                    2 => AND_REGISTER,
                    _ => ORR_REGISTER,
                };
                body.push(rd(rn(rm(word, right), left), register));
            }
            // Logical register, including the shifts that stage through the
            // variable-shift lowering. `ASRV` is left out: the decoder does
            // not claim it, so a generated `ASRV` would be a refusal rather
            // than a comparison.
            30..=39 => {
                let register = rng.register();
                let left = rng.register();
                let right = rng.register();
                let word = match rng.below(5) {
                    0 => EOR_REGISTER,
                    1 => LSLV,
                    2 => LSRV,
                    3 => AND_REGISTER,
                    _ => ORR_REGISTER,
                };
                body.push(rd(rn(rm(word, right), left), register));
            }
            // Multiply, multiply-add, multiply-high and extract.
            40..=47 => {
                let register = rng.register();
                let left = rng.register();
                let right = rng.register();
                let addend = rng.register();
                let word = match rng.below(3) {
                    0 => rd(rn(rm(MUL, right), left), register),
                    1 => rd(rn(rm(ra(MADD, addend), right), left), register),
                    _ => rd(rn(rm(UMULH, right), left), register),
                };
                body.push(word);
            }
            // The canonical clear. The bitfield extend aliases are left out:
            // the decoder does not claim them.
            48..=53 => {
                let register = rng.register();
                body.push(rd(MOV_XZR, register));
            }
            // Unsigned-offset loads and stores of every size.
            54..=66 => {
                let target = rng.register();
                // `LDRSW` has no unsigned-offset form in the decoder; it is
                // exercised through the register-offset list below.
                let word = rng.pick(&[LDR_X, STR_X, LDR_W, STR_W, LDRB, STRB, LDRH, STRH]);
                let scale = match word {
                    LDR_X | STR_X => 8,
                    LDR_W | STR_W => 4,
                    LDRH | STRH => 2,
                    _ => 1,
                };
                let slots = (DATA_SIZE as u32 / scale) as u64;
                let imm = rng.below(slots) as u32;
                body.push(unsigned_offset(word, target, imm));
            }
            // Register-offset loads and stores, with an aligned index.
            67..=76 => {
                let target = rng.register();
                // Every register-offset form here sets `S`, so the index
                // register holds an element index and the instruction shifts
                // it: eight bytes for the 64-bit accesses, four for `LDRSW`.
                // Bounded to the region, so the address stays mapped.
                let index = INDEX;
                let elements = (DATA_SIZE / 8) as u64;
                let offset = rng.below(elements);
                if rng.below(2) == 0 {
                    body.push(movz(index, offset as u16, 0));
                }
                let word = rng.pick(&[LDR_X_REGISTER, STR_X_REGISTER, LDRSW_REGISTER]);
                let (option, scale_bit) = match rng.below(3) {
                    0 => (0b011, 1),
                    1 => (0b010, 1),
                    _ => (0b110, 1),
                };
                body.push(register_offset(word, target, index, option, scale_bit));
            }
            // Forward branches: taken or not, they never form a loop, so every
            // generated sequence terminates.
            _ => {
                let target = body.len() + 1 + rng.below(2) as usize;
                if target >= body_length {
                    continue;
                }
                let kind = match rng.below(3) {
                    0 => BranchKind::Always,
                    // Condition 1111 is the `NV` encoding, which the decoder
                    // does not accept as a `B.cond`.
                    1 => BranchKind::Condition(rng.below(15) as u32),
                    _ => BranchKind::CompareAndBranchZero(rng.register(), rng.below(2) == 0),
                };
                patches.push(Patch {
                    index: body.len(),
                    target,
                    kind,
                });
                body.push(0);
            }
        }
    }

    for patch in &patches {
        let delta = (patch.target as i64) - (patch.index as i64);
        // `B` takes its displacement in the low 26 bits, in words; the
        // conditional and compare-and-branch forms take it in bits 23..=5.
        let imm19 = ((delta as u32) & 0x7FFFF) << 5;
        let imm26 = (delta as u32) & 0x03FF_FFFF;
        let word = match patch.kind {
            BranchKind::Always => 0x1400_0000 | imm26,
            BranchKind::Condition(condition) => 0x5400_0000 | imm19 | condition,
            BranchKind::CompareAndBranchZero(register, zero) => {
                (if zero { 0xB400_0000 } else { 0xB500_0000 }) | imm19 | register
            }
        };
        body[patch.index] = word;
    }

    let mut words = Vec::with_capacity(body.len() + 2);
    words.push(movz(DATA_BASE, (DATA_ADDRESS >> 16) as u16, 16));
    if DATA_ADDRESS & 0xFFFF != 0 {
        words.push(movk(DATA_BASE, (DATA_ADDRESS & 0xFFFF) as u16, 0));
    }
    words.push(movz(INDEX, rng.below((DATA_SIZE / 8) as u64) as u16, 0));
    words.extend(body);
    words.push(RET);

    Sequence {
        seed,
        words,
        arguments,
        memory,
    }
}

struct ObservedRun {
    state: ExecutionState,
    memory: GuestMemory,
}

/// Why a sequence could not be observed. The two cases mean different things:
/// a rejection is the decoder refusing a word, a runtime failure is the
/// interpreter refusing to finish the body it decoded.
enum RunError {
    Rejected(TranslationError),
    Runtime(String),
}

fn interpreter_run(
    backend: &InterpreterBackend,
    code: &[u8],
    case: &Sequence,
) -> Result<ObservedRun, RunError> {
    let block = backend
        .translate(&TranslationRequest {
            code,
            guest_address: GUEST_ADDRESS,
        })
        .map_err(RunError::Rejected)?;
    let plan = block
        .execution_plan()
        .expect("InterpreterBackend is missing an execution plan");
    let mut memory = case.memory.clone();
    let state = plan
        .execute_with_state(case.arguments, &mut memory, MAX_STEPS)
        .map_err(|error| RunError::Runtime(error.to_string()))?;
    Ok(ObservedRun { state, memory })
}

fn translator_run(
    backend: &TranslatorBackend,
    code: &[u8],
    case: &Sequence,
) -> Result<ObservedRun, TranslationError> {
    let block = backend.translate(&TranslationRequest {
        code,
        guest_address: GUEST_ADDRESS,
    })?;
    let machine_code = block
        .code()
        .expect("TranslatorBackend is missing x86_64 code");
    assert!(
        block.execution_plan().is_none(),
        "{}: TranslatorBackend fell back to an interpreted plan",
        case.label()
    );
    let executable = ExecutableCode::from_code(machine_code).unwrap_or_else(|error| {
        panic!(
            "failed to seal translated code for {}: {error}",
            case.label()
        )
    });

    let mut memory = case.memory.clone();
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
        // SAFETY: `translate` emits a block that follows this signature.
        std::mem::transmute(executable.as_ptr())
    };
    let result = entry(
        case.arguments[0],
        case.arguments[1],
        case.arguments[2],
        case.arguments[3],
        case.arguments[4],
        case.arguments[5],
        &mut context,
    );
    if context.fault != 0 {
        return Err(TranslationError::UnsupportedInstruction {
            word: 0,
            offset: context.fault as usize,
        });
    }
    let flags = Nzcv {
        n: context.flags & 0x8 != 0,
        z: context.flags & 0x4 != 0,
        c: context.flags & 0x2 != 0,
        v: context.flags & 0x1 != 0,
    };
    Ok(ObservedRun {
        state: ExecutionState {
            result,
            registers: context.registers,
            sp: context.sp,
            flags,
        },
        memory,
    })
}

#[test]
fn generated_sequences_agree_between_the_backends() {
    let interpreter = InterpreterBackend::new();
    let translator = TranslatorBackend::new();

    let mut compared = 0usize;
    let mut refused = 0usize;
    let mut failures: Vec<String> = Vec::new();

    for index in 0..SEQUENCES {
        let case = generate(SEED.wrapping_add(index as u64));
        let code = case.code();
        let expected = match interpreter_run(&interpreter, &code, &case) {
            Ok(observed) => observed,
            Err(RunError::Rejected(TranslationError::UnsupportedInstruction { word, offset })) => {
                // The generator is supposed to stay inside the decoded subset.
                // A word the decoder refuses means the generator emitted an
                // encoding the engine does not claim, so it is counted rather
                // than compared, and asserted to be zero below.
                failures.push(format!(
                    "{}: generated word {word:#010x} at offset {offset} is not decodable",
                    case.label()
                ));
                refused += 1;
                continue;
            }
            Err(RunError::Rejected(error)) => {
                failures.push(format!(
                    "{}: interpreter rejected the body: {error}",
                    case.label()
                ));
                continue;
            }
            Err(RunError::Runtime(error)) => {
                let words: Vec<String> = case.words.iter().map(|w| format!("{w:#010x}")).collect();
                failures.push(format!(
                    "{}: the interpreter could not finish a body it decoded: {error} words={}",
                    case.label(),
                    words.join(" ")
                ));
                continue;
            }
        };

        match translator_run(&translator, &code, &case) {
            Ok(translated) => {
                if translated.state.result != expected.state.result {
                    failures.push(format!(
                        "{}: translated return value {:#x} != interpreter {:#x}",
                        case.label(),
                        translated.state.result,
                        expected.state.result
                    ));
                }
                if translated.state != expected.state {
                    failures.push(format!(
                        "{}: final guest state differs: translated {:?} != interpreter {:?}",
                        case.label(),
                        translated.state,
                        expected.state
                    ));
                }
                if translated.memory != expected.memory {
                    failures.push(format!(
                        "{}: final guest memory image differs",
                        case.label()
                    ));
                }
                compared += 1;
            }
            Err(TranslationError::UnsupportedInstruction { word, offset }) => {
                failures.push(format!(
                    "{}: translator refused {word:#010x} at offset {offset}; a generated body is inside the decoded subset, so this is a lowering gap",
                    case.label()
                ));
            }
            Err(error) => {
                failures.push(format!(
                    "{}: translator returned an unexpected error: {error}",
                    case.label()
                ));
            }
        }
    }

    assert_eq!(
        refused, 0,
        "the generator emitted {} word(s) the decoder refuses; it must stay inside the decoded subset",
        refused
    );
    assert_eq!(
        compared, SEQUENCES,
        "only {compared} of {SEQUENCES} generated sequences were compared"
    );
    assert!(
        failures.is_empty(),
        "{} generated sequence failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
    eprintln!("randomized oracle: {compared} generated sequences agreed between the backends");
}

/// Write the generated corpus in the format `scripts/oracle-harness.py` reads,
/// so the same words can be adjudicated by qemu-aarch64. Only runs when
/// `ORACLE_RANDOM_DUMP` names an output path.
#[test]
fn dump_generated_sequences_for_oracle_harness() {
    let Ok(path) = std::env::var("ORACLE_RANDOM_DUMP") else {
        return;
    };
    let interpreter = InterpreterBackend::new();
    let mut out = String::from("[\n");
    for index in 0..SEQUENCES {
        let case = generate(SEED.wrapping_add(index as u64));
        let code = case.code();
        let observed = match interpreter_run(&interpreter, &code, &case) {
            Ok(observed) => observed,
            Err(RunError::Rejected(error)) => {
                panic!("{}: interpreter rejected the body: {error}", case.label())
            }
            Err(RunError::Runtime(error)) => {
                panic!(
                    "{}: interpreter could not finish the body: {error}",
                    case.label()
                )
            }
        };
        let words: Vec<String> = case
            .words
            .iter()
            .map(|word| format!("\"{word:#010x}\""))
            .collect();
        let mut initial = String::new();
        let mut final_memory = String::new();
        for (position, (base, bytes)) in oracle_regions(&case.memory).iter().enumerate() {
            if position > 0 {
                initial.push_str(", ");
                final_memory.push_str(", ");
            }
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            initial.push_str(&format!("{{\"base\": {base}, \"hex\": \"{hex}\"}}"));
            let mut after = String::new();
            for offset in (0..bytes.len()).step_by(8) {
                let value = observed.memory.read_u64(base + offset as u64).unwrap_or(0);
                for byte in value.to_le_bytes() {
                    after.push_str(&format!("{byte:02x}"));
                }
            }
            final_memory.push_str(&format!("{{\"base\": {base}, \"hex\": \"{after}\"}}"));
        }
        let registers: Vec<String> = observed
            .state
            .registers
            .iter()
            .map(|value| value.to_string())
            .collect();
        let flags = observed.state.flags;
        let nzcv = (u8::from(flags.n) << 3)
            | (u8::from(flags.z) << 2)
            | (u8::from(flags.c) << 1)
            | u8::from(flags.v);
        if index > 0 {
            out.push_str(",\n");
        }
        out.push_str(&format!(
            "  {{\"fixture\": \"random\", \"label\": {:?}, \"code_base\": {}, \"words\": [{}], \"arguments\": [{}], \"memory\": [{}], \"expected\": {}, \"state\": {{\"registers\": [{}], \"sp\": {}, \"entry_sp\": {}, \"nzcv\": {}, \"memory\": [{}]}}}}",
            case.label(),
            GUEST_ADDRESS,
            words.join(", "),
            case.arguments
                .iter()
                .map(|value| value.to_string())
                .collect::<Vec<_>>()
                .join(", "),
            initial,
            observed.state.result,
            registers.join(", "),
            observed.state.sp,
            case.memory.stack_pointer(),
            nzcv,
            final_memory
        ));
    }
    out.push_str("\n]\n");
    std::fs::write(&path, out).expect("write oracle dump");
    eprintln!("randomized oracle dump written to {path}");
}

/// The memory regions the oracle harness reproduces: everything the sequence
/// maps except the interpreter's default stack, which the emulator supplies.
fn oracle_regions(memory: &GuestMemory) -> Vec<(u64, Vec<u8>)> {
    memory
        .regions()
        .filter(|(base, _)| *base < 0x7ff0_0000_0000)
        .map(|(base, bytes)| (base, bytes.to_vec()))
        .collect()
}
