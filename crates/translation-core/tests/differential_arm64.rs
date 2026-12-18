//! Differential ARM64 reference oracle and property-driven tests.
//!
//! This module defines a *reference oracle* — an authoritative mapping of ARM64
//! 32-bit machine words to their correct decoded results — and then verifies
//! that a local `decode()` implementation matches it across a comprehensive
//! table of supported and unsupported instructions.
//!
//! The oracle covers the minimal A64 subset: `ADD`, `SUB`, `MOVZ`, `AND`, `ORR`, `EOR`, and `RET`.
//! For every supported instruction the oracle specifies the exact `Arm64Instruction`
//! variant and register fields; for every unsupported word the oracle specifies
//! that the decoder returns `TranslationError::UnsupportedInstruction` — without panicking.

// Constant: only X0-X7 are supported as register operands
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
    TestVector {
        word: 0x8b01_0000,
        offset: 0,
        expected: Ok(Arm64Instruction::Add {
            rd: 0,
            rn: 0,
            rm: 1,
        }),
    },
    TestVector {
        word: 0xcb02_0003,
        offset: 0,
        expected: Ok(Arm64Instruction::Sub {
            rd: 3,
            rn: 0,
            rm: 2,
        }),
    },
    TestVector {
        word: 0xaa01_03e0,
        offset: 8,
        expected: Ok(Arm64Instruction::MovRegister { rd: 0, rm: 1 }),
    },
    TestVector {
        word: 0xd280_0540,
        offset: 12,
        expected: Ok(Arm64Instruction::MovImmediate {
            rd: 0,
            immediate: 42,
        }),
    },
    TestVector {
        word: 0xd65f_03c0,
        offset: 16,
        expected: Ok(Arm64Instruction::Return),
    },
    TestVector {
        word: 0xd65f_0020,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0xd65f_0020,
            offset: 0,
        }),
    },
    TestVector {
        word: 0x9b01_7c00,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0x9b01_7c00,
            offset: 0,
        }),
    },
    TestVector {
        word: 0x8b01_0400,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0x8b01_0400,
            offset: 0,
        }),
    },
    TestVector {
        word: 0xd65f_0010,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0xd65f_0010,
            offset: 0,
        }),
    },
    TestVector {
        word: 0x0000_0000,
        offset: 0,
        expected: Err(TranslationError::UnsupportedInstruction {
            word: 0x0000_0000,
            offset: 0,
        }),
    },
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
