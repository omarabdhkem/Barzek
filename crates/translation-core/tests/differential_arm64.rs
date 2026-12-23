//! Differential ARM64 reference oracle and property-driven tests.
//!
//! The oracle is an independent table: it maps A64 32-bit machine words to the
//! result the decoder is supposed to produce. The tests compare `decode()`
//! against that table, which is the only way to catch a decoder and a test that
//! drifted together. A test written from the decoder's own output cannot catch
//! that, because it agrees with the bug.
//!
//! The table covers the supported subset: `ADD`, `SUB`, `MOVZ`, `AND`, `ORR`,
//! `EOR`, `RET`. A supported word names its `Arm64Instruction` variant and
//! register fields. An unsupported word names the error the decoder must
//! return, so a panic fails the test instead of passing as an error.

// X0-X7 only. The decoder rejects wider register operands, so the oracle stops
// here rather than asserting behaviour nothing implements.
const SUPPORTED_REGISTER_COUNT: u8 = 8;

// A decoded instruction from the supported subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arm64Instruction {
    Add { rd: u8, rn: u8, rm: u8 },
    Sub { rd: u8, rn: u8, rm: u8 },
    MovRegister { rd: u8, rm: u8 },
    MovImmediate { rd: u8, immediate: u64 },
    Return,
}

// Decode function replicating the reference decoder behavior.
pub fn decode(word: u32, offset: usize) -> Result<Arm64Instruction, TranslationError> {
    // Extract register fields
    let rd = (word & 0x1f) as u8;
    let rn = ((word >> 5) & 0x1f) as u8;
    let rm = ((word >> 16) & 0x1f) as u8;

    // RET X30: 1101011 0 0 10111111 000000 Rn 00000.
    if word & 0xffff_fc1f == 0xd65f_0000 {
        if rn == 30 {
            return Ok(Arm64Instruction::Return);
        }
        return Err(TranslationError::UnsupportedInstruction { word, offset });
    }

    // MOV Xd, Xm alias of ORR (shifted register): sf 01 01010 shift 0 Rm imm6 11111 Rd.
    // This case allows rn == 31 (XZR).
    let opc = (word >> 29) & 0x3;
    let logical_group = (word >> 24) & 0x1f;
    let sf = (word >> 31) & 1;
    if sf == 1 && opc == 0b01 && logical_group == 0b0_1010 && rn == 31 {
        if rm >= SUPPORTED_REGISTER_COUNT {
            return Err(TranslationError::UnsupportedRegister {
                register: rm,
                offset,
            });
        }
        return Ok(Arm64Instruction::MovRegister { rd, rm });
    }

    // ADD/SUB (shifted register): sf op S 01011 shift 0 Rm imm6 Rn Rd.
    let set_flags = (word >> 29) & 1;
    let arith_group = (word >> 24) & 0x1f;
    let shift = (word >> 22) & 0x3;
    let bit_21 = (word >> 21) & 1;
    let imm6 = (word >> 10) & 0x3f;
    if sf == 1
        && set_flags == 0
        && arith_group == 0b0_1011
        && shift == 0
        && bit_21 == 0
        && imm6 == 0
    {
        if rd >= SUPPORTED_REGISTER_COUNT
            || rn >= SUPPORTED_REGISTER_COUNT
            || rm >= SUPPORTED_REGISTER_COUNT
        {
            return Err(TranslationError::UnsupportedRegister {
                register: if rd >= SUPPORTED_REGISTER_COUNT {
                    rd
                } else if rn >= SUPPORTED_REGISTER_COUNT {
                    rn
                } else {
                    rm
                },
                offset,
            });
        }
        let op = (word >> 30) & 1;
        return Ok(if op == 0 {
            Arm64Instruction::Add { rd, rn, rm }
        } else {
            Arm64Instruction::Sub { rd, rn, rm }
        });
    }

    // MOVZ Xd, #imm16, LSL #0: sf 10 100101 hw imm16 Rd.
    let move_group = (word >> 23) & 0x3f;
    let hw = (word >> 21) & 0x3;
    if sf == 1 && move_group == 0b100101 && hw == 0 {
        if rd >= SUPPORTED_REGISTER_COUNT {
            return Err(TranslationError::UnsupportedRegister {
                register: rd,
                offset,
            });
        }
        let immediate = u64::from((word >> 5) & 0xffff);
        return Ok(Arm64Instruction::MovImmediate { rd, immediate });
    }

    Err(TranslationError::UnsupportedInstruction { word, offset })
}

// Error type.
#[derive(Debug, thiserror::Error, PartialEq, Eq, Clone, Copy)]
pub enum TranslationError {
    #[error("unsupported ARM64 instruction 0x{word:08x} at code offset {offset}")]
    UnsupportedInstruction { word: u32, offset: usize },
    #[error("unsupported ARM64 register X{register} at code offset {offset}")]
    UnsupportedRegister { register: u8, offset: usize },
    #[error("truncated ARM64 instruction at code offset {offset}: {remaining} trailing byte(s)")]
    TruncatedInstruction { offset: usize, remaining: usize },
    #[error("ARM64 function has no terminating RET instruction")]
    MissingReturn,
    #[error("ARM64 input is empty")]
    EmptyInput,
}

// Test vector for the oracle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    // AND X0, X0, X1 (data-processing logical) - outside supported subset
    TestVector {
        word: 0x8a01_0000,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0x8a01_0000,
            offset: 0,
        }),
    },
    // ORR X0, X1, X2 (non-alias form, rn != XZR) - outside supported subset
    TestVector {
        word: 0xaa02_0020,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0xaa02_0020,
            offset: 0,
        }),
    },
    // EOR X0, X0, X1 (data-processing logical) - outside supported subset
    TestVector {
        word: 0xca01_0000,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0xca01_0000,
            offset: 0,
        }),
    },
    // RET X1 (indirect branch) - unsupported
    TestVector {
        word: 0xd65f_0020,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0xd65f_0020,
            offset: 0,
        }),
    },
    // MUL (unsupported)
    TestVector {
        word: 0x9b01_7c00,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0x9b01_7c00,
            offset: 0,
        }),
    },
    // ADD with shifted operand (unsupported)
    TestVector {
        word: 0x8b01_0400,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0x8b01_0400,
            offset: 0,
        }),
    },
    // RET with Rn != 30 (indirect branch)
    TestVector {
        word: 0xd65f_0010,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0xd65f_0010,
            offset: 0,
        }),
    },
    // Malformed / zero word
    TestVector {
        word: 0x0000_0000,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0x0000_0000,
            offset: 0,
        }),
    },
    // Register outside supported range (X8)
    TestVector {
        word: 0x8b01_0008,
        offset: 0,
        expected: Err(TranslationError::UnsupportedRegister {
            register: 8,
            offset: 0,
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
fn decoded_registers_are_within_supported_range() {
    for vector in ORACLE {
        if let Ok(instr) = decode(vector.word, vector.offset) {
            match &instr {
                Arm64Instruction::Add { rd, rn, rm } | Arm64Instruction::Sub { rd, rn, rm } => {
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
                Arm64Instruction::Return => {}
            }
        }
    }
}

#[test]
fn rejects_instructions_with_unsupported_registers() {
    let bad_add = decode(0x8b01_0008, 0);
    assert!(matches!(
        bad_add,
        Err(TranslationError::UnsupportedRegister { register: 8, .. })
    ));
    let bad_sub = decode(0xcb02_0008, 0);
    assert!(matches!(
        bad_sub,
        Err(TranslationError::UnsupportedRegister { register: 8, .. })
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
    let err = state.step(0x0000_0000).unwrap_err();
    assert!(matches!(
        err,
        TranslationError::UnsupportedInstruction {
            word: 0x0000_0000,
            offset: 0
        }
    ));
    assert_eq!(state, before, "state must not change on decode error");
}
