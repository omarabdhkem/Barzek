//! Differential ARM64 decoder tests against an independent oracle table.
//!
//! The oracle maps A64 32-bit machine words to the result the real decoder in
//! `translation_core::arm64` is supposed to produce. The tests compare that
//! decoder against the table, which catches a decoder and a test that drifted
//! together. A test written from the decoder's own output cannot catch that,
//! because it agrees with the bug.
//!
//! The table covers the supported subset: `ADD`, `SUB`, shifted `ADD`/`SUB`,
//! `MOVZ`, `MOV`, `AND`, `ORR`, `EOR`, `RET`, and the branches through a
//! register - `BR`, `BLR`, and `RET Xn` for any register but X30, which is the
//! same indirect branch rather than a refusal - which decode so the interpreter
//! can execute them and the translator can refuse them by name unless the code
//! map resolves the GOT slot the register was loaded from. A decoded word names its
//! `Arm64Instruction` variant and register fields. An undecodable word names
//! the error the decoder must return, so a panic fails the test instead of
//! passing as an error.

use translation_core::TranslationError;
use translation_core::arm64::{Arm64Instruction, ExceptionKind, Shift, decode};

// The decoder accepts every architectural general-purpose register X0-X30.
// Register 31 is the zero register or the stack pointer depending on the
// encoding, and each decode site decides which one it means.
const SUPPORTED_REGISTER_COUNT: u8 = 31;

// Test vector for the oracle.
#[derive(Debug, PartialEq, Eq)]
struct TestVector {
    word: u32,
    offset: usize,
    expected: Result<Arm64Instruction, TranslationError>,
}

// Oracle table.
const ORACLE: &[TestVector] = &[
    // ADD X0, X0, X1
    TestVector {
        word: 0x8b01_0000,
        offset: 0,
        expected: Ok(Arm64Instruction::Add {
            rd: 0,
            rn: 0,
            rm: 1,
        }),
    },
    // SUB X3, X0, X2
    TestVector {
        word: 0xcb02_0003,
        offset: 0,
        expected: Ok(Arm64Instruction::Sub {
            rd: 3,
            rn: 0,
            rm: 2,
        }),
    },
    // MOV X0, X1 (ORR X0, XZR, X1 alias)
    TestVector {
        word: 0xaa01_03e0,
        offset: 8,
        expected: Ok(Arm64Instruction::MovRegister { rd: 0, rm: 1 }),
    },
    // MOVZ X0, #42
    TestVector {
        word: 0xd280_0540,
        offset: 12,
        expected: Ok(Arm64Instruction::MovImmediate {
            rd: 0,
            immediate: 42,
        }),
    },
    // RET X30
    TestVector {
        word: 0xd65f_03c0,
        offset: 16,
        expected: Ok(Arm64Instruction::Return),
    },
    // AND X0, X0, X1
    TestVector {
        word: 0x8a01_0000,
        offset: 0,
        expected: Ok(Arm64Instruction::And {
            rd: 0,
            rn: 0,
            rm: 1,
            shift: Shift::Lsl,
            amount: 0,
            invert: false,
        }),
    },
    // ORR X0, X1, X2
    TestVector {
        word: 0xaa02_0020,
        offset: 0,
        expected: Ok(Arm64Instruction::Orr {
            rd: 0,
            rn: 1,
            rm: 2,
            shift: Shift::Lsl,
            amount: 0,
            invert: false,
        }),
    },
    // EOR X0, X0, X1
    TestVector {
        word: 0xca01_0000,
        offset: 0,
        expected: Ok(Arm64Instruction::Eor {
            rd: 0,
            rn: 0,
            rm: 1,
            shift: Shift::Lsl,
            amount: 0,
            invert: false,
        }),
    },
    // RET X1: a branch through X1, not a refusal. This row required an error
    // until 9747046f ("arm64: RET Xn for any register but X30 is the branch it
    // is, not a refusal") made the decoder carry it; the premise expired with
    // that commit and the row moved here rather than being deleted, so the
    // vector still records what the decoder must do with the word.
    TestVector {
        word: 0xd65f_0020,
        offset: 0,
        expected: Ok(Arm64Instruction::BranchRegister { rn: 1 }),
    },
    // MOV X0, XZR (ORR X0, XZR, XZR)
    TestVector {
        word: 0xaa1f_03e0,
        offset: 0,
        expected: Ok(Arm64Instruction::MovZero { rd: 0 }),
    },
    // MUL X0, X0, X1 (MADD X0, X0, X1, XZR)
    TestVector {
        word: 0x9b01_7c00,
        offset: 0,
        expected: Ok(Arm64Instruction::MultiplyAdd {
            rd: 0,
            rn: 0,
            rm: 1,
            ra: 31,
        }),
    },
    // SMULH X0, X0, X1, the signed high multiply. This vector used to require a
    // refusal; `busybox ls -l` reaches the form at 0x488460, so the decoder now
    // carries it. The three operands are the ones `UMULH` names in the same row of
    // the table, and the sign comes from the interpreter's `i128` product - not
    // from this table agreeing with the decoder, which would prove nothing.
    TestVector {
        word: 0x9b41_7c00,
        offset: 0,
        expected: Ok(Arm64Instruction::MultiplyHighSigned {
            rd: 0,
            rn: 0,
            rm: 1,
        }),
    },
    // ADD X0, X0, X1, LSL #1
    TestVector {
        word: 0x8b01_0400,
        offset: 0,
        expected: Ok(Arm64Instruction::AddShifted {
            rd: 0,
            rn: 0,
            rm: 1,
            shift: Shift::Lsl,
            amount: 1,
        }),
    },
    // RET X2: the same form with a different register, and the reason the row
    // above is not enough on its own - a decoder that carried RET X1 by name
    // would pass that row and fail this one. Expired by the same commit,
    // 9747046f. The register is bits 9..5, so `ret x2` is 0x40 >> 5 = 2.
    TestVector {
        word: 0xd65f_0040,
        offset: 0,
        expected: Ok(Arm64Instruction::BranchRegister { rn: 2 }),
    },
    // 0xd65f0010 looks like `ret` and is not one: the register is bits 9..5 and
    // bits 4..0 are fixed zero, so 0x10 sets a bit inside the fixed-zero field.
    // That is rn = 0 with an illegal low bit, an unallocated encoding, and the
    // decoder refuses it. Kept as its own row because a word that resembles the
    // family and is not in it is exactly what goes wrong quietly.
    TestVector {
        word: 0xd65f_0010,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0xd65f0010,
            offset: 0,
        }),
    },
    // TBZ X0, #3, +8
    TestVector {
        word: 0x3618_0040,
        offset: 0,
        expected: Ok(Arm64Instruction::TestBitBranch {
            rt: 0,
            bit: 3,
            nonzero: false,
            displacement: 8,
        }),
    },
    // TBNZ X0, #63, +8
    TestVector {
        word: 0xb7f8_0040,
        offset: 0,
        expected: Ok(Arm64Instruction::TestBitBranch {
            rt: 0,
            bit: 63,
            nonzero: true,
            displacement: 8,
        }),
    },
    // BR X0: a branch through a register decodes, and carries the register.
    TestVector {
        word: 0xd61f_0000,
        offset: 0,
        expected: Ok(Arm64Instruction::BranchRegister { rn: 0 }),
    },
    // BLR X1: a call through a register decodes, and carries the register.
    TestVector {
        word: 0xd63f_0020,
        offset: 0,
        expected: Ok(Arm64Instruction::BranchLinkRegister { rn: 1 }),
    },
    // BLR X30: the register field is the whole of the instruction, so a high
    // register has to come back as itself.
    TestVector {
        word: 0xd63f_03c0,
        offset: 12,
        expected: Ok(Arm64Instruction::BranchLinkRegister { rn: 30 }),
    },
    // UDF #0: the permanently-undefined encoding. This vector used to require a
    // refusal, and that was the bug - the architecture defines the word as an
    // instruction that traps, and a body whose extent carries alignment padding
    // ends in it. Refusing the word refused the function: `__set_thread_area` in
    // a musl static binary is twelve bytes of code in a sixteen-byte range.
    TestVector {
        word: 0x0000_0000,
        offset: 0,
        expected: Ok(Arm64Instruction::Exception {
            kind: ExceptionKind::Undefined,
            immediate: 0,
        }),
    },
    // UDF #7 carries its immediate, so a decoder that hardcodes zero fails here.
    TestVector {
        word: 0x0000_0007,
        offset: 0,
        expected: Ok(Arm64Instruction::Exception {
            kind: ExceptionKind::Undefined,
            immediate: 7,
        }),
    },
    // A word in the same space the decoder still refuses: this is what an
    // unsupported word looks like, and it is not the zero word.
    TestVector {
        word: 0x0420_e3e7,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0x0420_e3e7,
            offset: 0,
        }),
    },
    // ADD X8, X0, X1 - registers above X7 are ordinary operands.
    TestVector {
        word: 0x8b01_0008,
        offset: 0,
        expected: Ok(Arm64Instruction::Add {
            rd: 8,
            rn: 0,
            rm: 1,
        }),
    },
];

#[test]
fn decodes_according_to_reference_oracle() {
    for vector in ORACLE {
        let result = decode(vector.word, vector.offset);
        assert_eq!(
            result, vector.expected,
            "Oracle mismatch at word=0x{:08x}, offset={}:\n  got:      {:?}\n  expected: {:?}",
            vector.word, vector.offset, result, vector.expected
        );
    }
}

#[test]
fn decoder_never_panics_on_oracle_words() {
    for vector in ORACLE {
        let _ = decode(vector.word, vector.offset);
    }
}

#[test]
fn every_ret_row_states_the_register_its_word_encodes() {
    // A vector is a claim about an encoding, and the claim has to agree with the
    // word it carries. `RET Xn` is 0xd65f0000 | (n << 5), bits 4..0 zero, and X30
    // is the plain `ret`; a word with those upper bits and a nonzero bit below the
    // register is unallocated and must be refused. A row written from the register
    // it wanted rather than from the word is a test of the comment above it - one
    // such row cost a gate run to find. This is that check.
    //
    // The upper bits are the family, bits 9..5 are the register, and bits 4..0
    // decide whether the word is the instruction or the hole next to it.
    const UPPER: u32 = 0xffff_fc00;
    const BASE: u32 = 0xd65f_0000;
    let mut decoded = 0;
    let mut refused = 0;
    for vector in ORACLE {
        if vector.word & UPPER != BASE {
            continue;
        }
        let rn = ((vector.word >> 5) & 0x1f) as u8;
        if vector.word & 0x1f != 0 {
            assert!(
                matches!(vector.expected, Err(_)),
                "the row at 0x{:08x} is in the RET family with bits 4..0 = {:#07b}, which is \
                 unallocated, so the decoder must refuse it",
                vector.word,
                vector.word & 0x1f
            );
            refused += 1;
            continue;
        }
        match &vector.expected {
            Ok(Arm64Instruction::Return) => {
                assert_eq!(
                    rn, 30,
                    "the row at 0x{:08x} expects Return, but its bits 9..5 encode rn = {rn}; \
                     only RET X30 is the plain return",
                    vector.word
                );
            }
            Ok(Arm64Instruction::BranchRegister { rn: claimed }) => {
                assert_ne!(
                    rn, 30,
                    "the row at 0x{:08x} expects a branch through X30, but RET X30 is Return",
                    vector.word
                );
                assert_eq!(
                    *claimed, rn,
                    "the row at 0x{:08x} claims rn = {claimed}, but its bits 9..5 encode {rn}",
                    vector.word
                );
            }
            Ok(other) => panic!(
                "the row at 0x{:08x} is in the RET family and expects {other:?}; a RET word \
                 decodes as Return or BranchRegister",
                vector.word
            ),
            Err(_) => panic!(
                "the row at 0x{:08x} expects a refusal, but its bits 4..0 are zero, so the \
                 word is a legal RET Xn and the decoder must carry it",
                vector.word
            ),
        }
        decoded += 1;
    }
    assert!(
        decoded > 0,
        "no RET row in the table expects a decode, so this check would pass by finding nothing"
    );
    assert!(
        refused > 0,
        "no RET-family row expects a refusal, so the unallocated-encoding case is not covered"
    );
}

#[test]
fn decoded_registers_are_within_supported_range() {
    for vector in ORACLE {
        if let Ok(instr) = decode(vector.word, vector.offset) {
            match &instr {
                Arm64Instruction::Add { rd, rn, rm } | Arm64Instruction::Sub { rd, rn, rm } => {
                    assert!(*rd < SUPPORTED_REGISTER_COUNT);
                    assert!(*rn < SUPPORTED_REGISTER_COUNT);
                    assert!(*rm < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::AddShifted { rd, rn, rm, .. }
                | Arm64Instruction::SubShifted { rd, rn, rm, .. } => {
                    assert!(*rd < SUPPORTED_REGISTER_COUNT);
                    assert!(*rn < SUPPORTED_REGISTER_COUNT);
                    assert!(*rm < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::And { rd, rn, rm, .. }
                | Arm64Instruction::Orr { rd, rn, rm, .. }
                | Arm64Instruction::Eor { rd, rn, rm, .. } => {
                    assert!(*rd < SUPPORTED_REGISTER_COUNT);
                    assert!(*rn < SUPPORTED_REGISTER_COUNT);
                    assert!(*rm < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::MovZero { rd } => {
                    assert!(*rd < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::MultiplyAdd { rd, rn, rm, .. }
                | Arm64Instruction::MultiplyAdd32 { rd, rn, rm, .. }
                | Arm64Instruction::MultiplySub { rd, rn, rm, .. }
                | Arm64Instruction::MultiplySub32 { rd, rn, rm, .. } => {
                    assert!(*rd < SUPPORTED_REGISTER_COUNT);
                    assert!(*rn < SUPPORTED_REGISTER_COUNT);
                    assert!(*rm < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::MultiplyHighUnsigned { rd, rn, rm }
                | Arm64Instruction::MultiplyHighSigned { rd, rn, rm } => {
                    assert!(*rd < SUPPORTED_REGISTER_COUNT);
                    assert!(*rn < SUPPORTED_REGISTER_COUNT);
                    assert!(*rm < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::Extract { rd, rn, rm, .. }
                | Arm64Instruction::Extract32 { rd, rn, rm, .. } => {
                    assert!(*rd < SUPPORTED_REGISTER_COUNT);
                    assert!(*rn < SUPPORTED_REGISTER_COUNT);
                    assert!(*rm < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::MovRegister { rd, rm } => {
                    assert!(*rd < SUPPORTED_REGISTER_COUNT);
                    assert!(*rm < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::MovImmediate { rd, .. } => {
                    assert!(*rd < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::TestBitBranch { rt, .. } => {
                    assert!(*rt < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::BranchRegister { rn }
                | Arm64Instruction::BranchLinkRegister { rn } => {
                    assert!(*rn < SUPPORTED_REGISTER_COUNT);
                }
                Arm64Instruction::Return | Arm64Instruction::Exception { .. } => {}
                other => panic!("oracle decoded an unchecked instruction: {other:?}"),
            }
        }
    }
}

#[test]
fn reads_register_31_as_the_operand_the_encoding_documents() {
    // A field of 31 is the stack pointer only in the encodings that document
    // it, and the zero register everywhere else. In the shifted-register
    // ADD/SUB with `S` clear, `Rn` is the stack pointer and `Rd` is the zero
    // register - so `add xzr, x0, x1` discards its sum rather than being
    // refused. This test used to require a refusal; the image's own
    // `subs xzr, xzr, x3, lsr #32` is the word that showed the premise was
    // wrong.
    assert!(matches!(
        decode(0x8b01_001f, 0),
        Ok(Arm64Instruction::Add {
            rd: 31,
            rn: 0,
            rm: 1
        })
    ));
    assert!(matches!(
        decode(0xcb02_001f, 0),
        Ok(Arm64Instruction::Sub {
            rd: 31,
            rn: 0,
            rm: 2
        })
    ));
}

/// Minimal register-file model used as a differential oracle for state transitions.
/// Covers X0-X30, SP, and PC. Only the subset instructions mutate state; unsupported
/// instructions return an error without mutating state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CpuState {
    x: [u64; 31],
    sp: u64,
    pc: u64,
}

impl CpuState {
    fn new(pc: u64) -> Self {
        Self {
            x: [0; 31],
            sp: 0,
            pc,
        }
    }

    fn step(&mut self, word: u32) -> Result<(), TranslationError> {
        let instr = decode(word, self.pc as usize)?;
        match instr {
            Arm64Instruction::Add { rd, rn, rm } => {
                self.x[rd as usize] = self.x[rn as usize].wrapping_add(self.x[rm as usize]);
                self.pc += 4;
            }
            Arm64Instruction::Sub { rd, rn, rm } => {
                self.x[rd as usize] = self.x[rn as usize].wrapping_sub(self.x[rm as usize]);
                self.pc += 4;
            }
            Arm64Instruction::MovRegister { rd, rm } => {
                self.x[rd as usize] = self.x[rm as usize];
                self.pc += 4;
            }
            Arm64Instruction::MovImmediate { rd, immediate } => {
                self.x[rd as usize] = immediate;
                self.pc += 4;
            }
            Arm64Instruction::Return => {
                // RET does not modify general-purpose registers in this model; PC is left as-is.
            }
            other => panic!("test CPU model does not implement {other:?}"),
        }
        Ok(())
    }
}

#[test]
fn differential_state_transitions_match_oracle() {
    // Program: MOVZ X0,#5; MOVZ X1,#3; ADD X2,X0,X1; SUB X3,X2,X1; RET
    let mut state = CpuState::new(0);

    state.step(0xd28000a0).expect("MOVZ X0,#5"); // MOVZ X0, #5
    assert_eq!(state.x[0], 5);
    assert_eq!(state.pc, 4);

    state.step(0xd2800061).expect("MOVZ X1,#3"); // MOVZ X1, #3
    assert_eq!(state.x[1], 3);
    assert_eq!(state.pc, 8);

    state.step(0x8b010002).expect("ADD X2,X0,X1"); // ADD X2, X0, X1
    assert_eq!(state.x[2], 8);
    assert_eq!(state.pc, 12);

    state.step(0xcb010043).expect("SUB X3,X2,X1"); // SUB X3, X2, X1
    assert_eq!(state.x[3], 5);
    assert_eq!(state.pc, 16);

    state.step(0xd65f03c0).expect("RET"); // RET
    // PC unchanged by RET in this minimal model
    assert_eq!(state.pc, 16);
    assert_eq!(state.sp, 0);

    // Ensure untouched registers remain zero.
    for (reg, value) in state.x.iter().enumerate().skip(4) {
        assert_eq!(*value, 0, "X{reg} should remain untouched");
    }
    assert_eq!(state.sp, 0);
}

#[test]
fn unsupported_instruction_does_not_mutate_state() {
    let mut state = CpuState::new(0);
    state.x[0] = 42;
    let before = state.clone();
    // `0x0420_e3e7` is a word the decoder refuses, and it is deliberately not
    // the zero word: `0x0000_0000` is `udf #0`, which decodes to a trap.
    let err = state.step(0x0420_e3e7).unwrap_err();
    assert!(matches!(
        err,
        TranslationError::UnsupportedInstruction {
            word: 0x0420_e3e7,
            offset: 0
        }
    ));
    assert_eq!(state, before, "state must not change on decode error");
}
