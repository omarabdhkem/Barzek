//! Decoder for the implemented 64-bit ARMv8 integer/control-flow subset.

use crate::error::TranslationError;

/// A64 conditional branch conditions supported by the reference executor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    /// Equal (`==`).
    Eq,
    /// Not equal (`!=`).
    Ne,
    /// Carry set, or unsigned higher or same (`>=`).
    Cs,
    /// Carry clear, or unsigned lower (`<`).
    Cc,
    /// Signed less than (`<`).
    Lt,
    /// Signed less than or equal (`<=`).
    Le,
    /// Signed greater than (`>`).
    Gt,
    /// Signed greater than or equal (`>=`).
    Ge,
    /// Unsigned higher (`C == 1` and `Z == 0`).
    Hi,
    /// Unsigned lower or same (`C == 0` or `Z == 1`).
    Ls,
    /// Minus, negative (`N == 1`).
    Mi,
    /// Plus, positive or zero (`N == 0`).
    Pl,
    /// Overflow (`V == 1`).
    Vs,
    /// No overflow (`V == 0`).
    Vc,
    /// Always taken.
    Al,
}

/// Shift kinds accepted as shifted-register operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    /// Logical shift left.
    Lsl,
    /// Logical shift right.
    Lsr,
    /// Arithmetic shift right.
    Asr,
    /// Rotate right, which only the variable-shift form has.
    Ror,
}

/// The Advanced SIMD three-same integer operations this engine implements.
///
/// Only the operations a libc string or memory path uses are here. Every other
/// opcode in the group is refused by name at decode, so an unknown operation
/// stops the block rather than becoming a no-op that silently corrupts a vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VectorOperation {
    /// `EOR Vd, Vn, Vm`: bitwise exclusive or.
    Eor,
    /// `ORR Vd, Vn, Vm`: bitwise or.
    Orr,
    /// `AND Vd, Vn, Vm`: bitwise and.
    And,
    /// `BIC Vd, Vn, Vm`: and with the complement of the second source.
    Bic,
    /// `UMAXP Vd, Vn, Vm`: the larger of each adjacent pair of elements in the
    /// concatenation of the two sources.
    ///
    /// A pairwise operation, and exact rather than approximated: every output
    /// lane is one named input lane chosen by a rule the manual states. The
    /// concatenation is the second source first and the first source after it,
    /// so the low half of the output comes from `Vm` and the high half from `Vn`.
    UnsignedMaxPairwise,
    /// `BIT Vd, Vn, Vm`: insert each bit of the first source into the
    /// destination where the second source's bit is one, leaving the rest.
    ///
    /// Three operands, not two: the destination is also an input, which is why
    /// it is here and not in a two-source table.
    Bit,
    /// `ADD Vd, Vn, Vm`: element-wise addition.
    Add,
    /// `SUB Vd, Vn, Vm`: element-wise subtraction.
    Sub,
    /// `CMEQ Vd, Vn, Vm`: element-wise equality, all ones where equal.
    CompareEqual,
    /// `CMHS Vd, Vn, Vm`: unsigned greater than or equal, all ones where true.
    CompareGreaterEqualUnsigned,
    /// `CMHI Vd, Vn, Vm`: unsigned greater than, all ones where true.
    CompareGreaterUnsigned,
    /// `UMAX Vd, Vn, Vm`: element-wise unsigned maximum.
    UnsignedMax,
    /// `UMIN Vd, Vn, Vm`: element-wise unsigned minimum.
    UnsignedMin,
    /// `SQADD Vd, Vn, Vm`: signed saturating addition.
    SignedSaturatingAdd,
    /// `UQADD Vd, Vn, Vm`: unsigned saturating addition.
    UnsignedSaturatingAdd,
    /// `UQSUB Vd, Vn, Vm`: unsigned saturating subtraction.
    UnsignedSaturatingSub,
    /// `UABD Vd, Vn, Vm`: unsigned absolute difference, `|Vn - Vm|` per element.
    UnsignedAbsoluteDifference,
    /// `UHSUB Vd, Vn, Vm`: unsigned halving subtract, `(Vn - Vm) >> 1` with the
    /// difference taken as a signed value and the shift arithmetic.
    UnsignedHalvingSub,
    /// `UQSHL (register) Vd, Vn, Vm`: each element shifted by a signed count taken
    /// from the second source, saturating toward the largest unsigned value.
    UnsignedShiftLeft,
    /// `UQRSHL Vd, Vn, Vm`: the same shift, with a right shift rounded by adding
    /// half of the shift before it shifts.
    UnsignedRoundingShiftLeft,
    /// `ADDP Vd, Vn, Vm`: the sum of each adjacent pair across the two sources.
    AddPairwise,
    /// `UMINP Vd, Vn, Vm`: the unsigned minimum of each adjacent pair.
    UnsignedMinPairwise,
    /// `ORN Vd, Vn, Vm`: `Vn | ~Vm`, byte-wide.
    Orn,
    /// `SSHL Vd, Vn, Vm`: shift each element left by the low byte of the
    /// corresponding element of the second source, negative shifts going right.
    SignedShiftLeft,
}

/// How the index register of a register-offset load or store is extended
/// before it is added to the base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexExtend {
    /// `lsl`/`uxtx`: the index is used at its full width.
    Lsl,
    /// `uxtw`: the low 32 bits of the index, zero-extended.
    Uxtw,
    /// `sxtw`: the low 32 bits of the index, sign-extended.
    Sxtw,
    /// `sxtx`: the index at its full width.
    Sxtx,
}

/// Conditional select operations. They share one encoding and differ only in
/// the value written when the condition does not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectOp {
    /// `CSEL`: write `Xn` when the condition holds, else `Xm`.
    Csel,
    /// `CSINC`: write `Xn` when the condition holds, else `Xm + 1`.
    Csinc,
    /// `CSINV`: write `Xn` when the condition holds, else `!Xm`.
    Csinv,
    /// `CSNEG`: write `Xn` when the condition holds, else `-Xm`.
    Csneg,
}

/// Addressing mode for indexed load/store instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressMode {
    /// Signed offset without base register writeback.
    Offset,
    /// Apply the offset before the access and write the address back.
    PreIndex,
    /// Access memory first, then write the updated address back.
    PostIndex,
}

/// The operation behind a compare-immediate encoding.
///
/// `CMP` is a pseudo-instruction: assemblers emit it as `SUBS` with the zero
/// register as destination, and compilers also emit the `ADDS` form. The two
/// set `C` differently - carry out of the add versus no-borrow out of the
/// subtract - so the decoder keeps which one it saw rather than folding both
/// into a subtraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareOperation {
    /// `ADDS`: the flags of `Xn + immediate`.
    Add,
    /// `SUBS`: the flags of `Xn - immediate`.
    Subtract,
}

/// The operations of the data-processing (1 source) group.
///
/// Each is defined on the register as a whole: the byte reversals name their
/// granularity, and `CLS` counts the bits after the sign bit that equal it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OneSourceOperation {
    /// `RBIT`: reverse the order of the bits in the register.
    ReverseBits,
    /// `REV16`: reverse the byte order within each halfword.
    ReverseBytesInHalfwords,
    /// `REV32`: reverse the byte order within each word. 64-bit only.
    ReverseBytesInWords,
    /// `REV`: reverse the byte order of the whole register.
    ReverseBytes,
    /// `CLZ`: count the leading zero bits.
    CountLeadingZeros,
    /// `CLS`: count the leading bits that match the sign bit.
    CountLeadingSignBits,
}

/// The four conversions that move a value between an integer and a double.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FpConvertOperation {
    /// `scvtf`: a signed integer to a double.
    IntToFloatSigned,
    /// `ucvtf`: an unsigned integer to a double.
    IntToFloatUnsigned,
    /// `fcvtzs`: a double to a signed integer, rounded toward zero.
    FloatToIntSigned,
    /// `fcvtzu`: a double to an unsigned integer, rounded toward zero.
    FloatToIntUnsigned,
}

/// The four arithmetic operations a two-source floating-point row can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FpArithmeticOperation {
    /// `fdiv`.
    Div,
    /// `fadd`.
    Add,
    /// `fsub`.
    Sub,
    /// `fmul`.
    Mul,
}

/// Which register files the two register fields of an `FMOV` name.
///
/// The encoding has two groups and three operand classes, and the class is a
/// property of the row rather than of a bit: in the one-source group both `Rn`
/// and `Rd` index the vector file, in the conversion group exactly one of them
/// names a general-purpose register, and the element form is the one conversion
/// row whose destination is a vector register but whose write is a
/// read-modify-write rather than a whole-register write.
///
/// A field that selects among three things cannot be a bool. The bool this
/// replaces said "the destination is a GPR", so the other half of the space -
/// both operands in the vector file - was indistinguishable from "the source is
/// a GPR", and `fmov s31, s0` read `X0` as its source and then zero-filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FpMoveForm {
    /// `fmov <Vd>.<T>, <Vn>.<T>`: vector register to vector register, both
    /// fields in the vector file. The write zeroes the bytes above the width.
    ScalarToScalar,
    /// `fmov <Sd>, <Wn>` / `fmov <Dd>, <Xn>`: a general-purpose register into a
    /// vector register's low bytes, zero-filling above the width.
    GprToScalar,
    /// `fmov <Xd>, <Dn>`: the low eight bytes of a vector register into a
    /// general-purpose register.
    ScalarToGpr,
    /// `fmov <Vd>.D[1], <Xn>`: a general-purpose register into bytes 8..16 of a
    /// vector register, keeping bytes 0..8.
    GprToElement,
    /// `fmov <Xd>, <Vn>.D[1]`: bytes 8..16 of a vector register into a
    /// general-purpose register. The low half is not read and nothing is
    /// written back to the vector register.
    ElementToGpr,
}

/// A decoded instruction from the reference subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arm64Instruction {
    /// Architectural hint (NOP, YIELD, BTI, pointer-authentication hints and
    /// the rest of the HINT space). The architecture requires these to execute
    /// as NOPs when their feature is absent, so they retire without changing
    /// architectural state.
    Hint {
        /// The 7-bit hint immediate (`CRm:op2`).
        immediate: u8,
    },
    /// `DMB`, `DSB` or `ISB`: an ordering constraint on one guest thread.
    ///
    /// The guest is single-threaded here and the translator rebuilds its state
    /// per body, so these retire without emitting anything - which is what they
    /// ask for, rather than a lowering that cannot be observed. `DMB`/`DSB`
    /// order memory accesses between observers, and there is one observer;
    /// `ISB` discards fetched instructions, and no instruction is fetched
    /// speculatively across a body boundary here.
    Barrier {
        /// Which barrier.
        kind: BarrierKind,
    },
    /// `ADD Xd, Xn, Xm` (64-bit, shifted register, no flags).
    Add {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Second source register (`Xm`).
        rm: u8,
    },
    /// `SUB Xd, Xn, Xm` (64-bit, shifted register, no flags).
    Sub {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Second source register (`Xm`).
        rm: u8,
    },
    /// `ADD Xd, Xn, Xm, shift #amount` (64-bit, shifted register).
    AddShifted {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Second source register (`Xm`).
        rm: u8,
        /// Shift applied to `Xm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `SUB Xd, Xn, Xm, shift #amount` (64-bit, shifted register).
    SubShifted {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Second source register (`Xm`).
        rm: u8,
        /// Shift applied to `Xm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `ADDS Wd, Wn, Wm, shift #amount` (32-bit, shifted register, sets flags).
    Adds32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Second source register (`Wm`).
        rm: u8,
        /// Shift applied to `Wm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `SUBS Wd, Wn, Wm, shift #amount` (32-bit, shifted register, sets flags).
    Subs32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Second source register (`Wm`).
        rm: u8,
        /// Shift applied to `Wm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `ADDS Xd, Xn, Xm, shift #amount` (64-bit, shifted register, sets flags).
    Adds {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Second source register (`Xm`).
        rm: u8,
        /// Shift applied to `Xm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `SUBS Xd, Xn, Xm, shift #amount` (64-bit, shifted register, sets flags).
    Subs {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Second source register (`Xm`).
        rm: u8,
        /// Shift applied to `Xm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `AND Xd, Xn, #immediate` (64-bit logical immediate, no flags).
    AndImmediate {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Expanded bitmask.
        immediate: u64,
    },
    /// `ANDS` against a bitmask immediate, and its alias `TST`. Both widths.
    AndsImmediate {
        /// Destination, discarded when 31.
        rd: u8,
        /// Left operand, the zero register when 31.
        rn: u8,
        /// The expanded bitmask.
        immediate: u64,
        /// Whether the 64-bit form was decoded.
        wide: bool,
    },
    /// `ANDS`/`BICS` against a shifted register, the flag-setting quarter of the
    /// logical shifted-register group. Both widths.
    AndsShifted {
        /// Destination, discarded when 31 - the `TST` and `BICS`-twin forms.
        rd: u8,
        /// Left operand, the zero register when 31.
        rn: u8,
        /// The source of the shifted operand, the zero register when 31.
        rm: u8,
        /// How the right operand is shifted before the operation.
        shift: Shift,
        /// Shift amount.
        amount: u8,
        /// `BICS` when set: the shifted operand is inverted before the AND.
        invert: bool,
        /// Whether the 64-bit form was decoded.
        wide: bool,
    },
    /// `ORR Xd, Xn, #immediate` (64-bit logical immediate, no flags).
    OrrImmediate {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Expanded bitmask.
        immediate: u64,
    },
    /// `EOR Xd, Xn, #immediate` (64-bit logical immediate, no flags).
    EorImmediate {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Expanded bitmask.
        immediate: u64,
    },
    /// `AND Wd, Wn, #immediate` (32-bit logical immediate, no flags).
    AndImmediate32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Expanded bitmask, in the low 32 bits.
        immediate: u32,
    },
    /// `ORR Wd, Wn, #immediate` (32-bit logical immediate, no flags).
    OrrImmediate32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Expanded bitmask, in the low 32 bits.
        immediate: u32,
    },
    /// `EOR Wd, Wn, #immediate` (32-bit logical immediate, no flags).
    EorImmediate32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Expanded bitmask, in the low 32 bits.
        immediate: u32,
    },

    /// `ADDS Wd, Wn, #immediate` (32-bit immediate, sets flags).
    AddsImmediate32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Unshifted immediate, already scaled by `LSL #12` when encoded.
        immediate: u64,
    },
    /// `SUBS Wd, Wn, #immediate` (32-bit immediate, sets flags).
    SubsImmediate32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Unshifted immediate, already scaled by `LSL #12` when encoded.
        immediate: u64,
    },

    /// `ADD Xd, Xn, #immediate` (64-bit immediate, no flags).
    AddImmediate {
        /// Destination register (`Xd`).
        rd: u8,
        /// Source register (`Xn`).
        rn: u8,
        /// Unsigned immediate (optionally shifted left by 12).
        immediate: u64,
    },
    /// `ADD Wd, Wn, #immediate` (32-bit immediate, no flags). The result is
    /// zero-extended into the 64-bit destination register.
    AddImmediate32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// Source register (`Wn`).
        rn: u8,
        /// Unsigned immediate (optionally shifted left by 12).
        immediate: u64,
    },
    /// `SUB Wd, Wn, #immediate` (32-bit immediate, no flags).
    SubImmediate32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// Source register (`Wn`).
        rn: u8,
        /// Unsigned immediate (optionally shifted left by 12).
        immediate: u64,
    },
    /// `SUB Xd, Xn, #immediate` (64-bit immediate, no flags).
    SubImmediate {
        /// Destination register (`Xd`).
        rd: u8,
        /// Source register (`Xn`).
        rn: u8,
        /// Unsigned immediate (optionally shifted left by 12).
        immediate: u64,
    },
    /// `ADDS Xd, Xn, #immediate` (64-bit immediate, sets flags). Register 31
    /// in either place is the SP or XZR encoding, which stays unsupported
    /// rather than being guessed at.
    AddsImmediate {
        /// Destination register (`Xd`).
        rd: u8,
        /// Source register (`Xn`).
        rn: u8,
        /// Unsigned immediate (optionally shifted left by 12).
        immediate: u64,
    },
    /// `SUBS Xd, Xn, #immediate` (64-bit immediate, sets flags).
    SubsImmediate {
        /// Destination register (`Xd`).
        rd: u8,
        /// Source register (`Xn`).
        rn: u8,
        /// Unsigned immediate (optionally shifted left by 12).
        immediate: u64,
    },
    /// `MADD Xd, Xn, Xm, Xa` (64-bit multiply-add). An `Xa` of 31 is the
    /// zero register, which is the `MUL Xd, Xn, Xm` alias.
    MultiplyAdd {
        /// Destination register (`Xd`).
        rd: u8,
        /// First multiplicand (`Xn`).
        rn: u8,
        /// Second multiplicand (`Xm`).
        rm: u8,
        /// Addend (`Xa`), or 31 for the `MUL` alias.
        ra: u8,
    },
    /// `MADD Wd, Wn, Wm, Wa` (32-bit multiply-add). The product and the sum
    /// are 32-bit and the result is zero-extended.
    MultiplyAdd32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First multiplicand (`Wn`).
        rn: u8,
        /// Second multiplicand (`Wm`).
        rm: u8,
        /// Addend (`Wa`), or 31 for the `MUL` alias.
        ra: u8,
    },
    /// `MSUB Xd, Xn, Xm, Xa` (64-bit multiply-subtract), whose `MNEG`
    /// alias has 31 as the subtrahend base.
    MultiplySub {
        /// Destination register (`Xd`).
        rd: u8,
        /// First multiplicand (`Xn`).
        rn: u8,
        /// Second multiplicand (`Xm`).
        rm: u8,
        /// Subtrahend base (`Xa`), or 31 for the `MNEG` alias.
        ra: u8,
    },
    /// `MSUB Wd, Wn, Wm, Wa` (32-bit multiply-subtract).
    MultiplySub32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First multiplicand (`Wn`).
        rn: u8,
        /// Second multiplicand (`Wm`).
        rm: u8,
        /// Subtrahend base (`Wa`), or 31 for the `MNEG` alias.
        ra: u8,
    },
    /// `UMULH Xd, Xn, Xm`: the high 64 bits of the unsigned 128-bit product.
    MultiplyHighUnsigned {
        /// Destination register (`Xd`).
        rd: u8,
        /// First multiplicand (`Xn`).
        rn: u8,
        /// Second multiplicand (`Xm`).
        rm: u8,
    },
    /// `SMULH Xd, Xn, Xm`: the high 64 bits of the signed 128-bit product.
    MultiplyHighSigned {
        /// Destination register (`Xd`).
        rd: u8,
        /// First multiplicand (`Xn`).
        rn: u8,
        /// Second multiplicand (`Xm`).
        rm: u8,
    },
    /// `EXTR Xd, Xn, Xm, #lsb`: a funnel shift across the register pair,
    /// which is the `ROR Xd, Xm, #lsb` alias when `Xn` and `Xm` are equal.
    Extract {
        /// Destination register (`Xd`).
        rd: u8,
        /// Register supplying the low half of the shifted pair (`Xn`).
        rn: u8,
        /// Register supplying the high half of the shifted pair (`Xm`).
        rm: u8,
        /// Bit position the pair is shifted right by, in `0..=63`.
        lsb: u8,
    },
    /// `EXTR Wd, Wn, Wm, #lsb` (32-bit funnel shift), zero-extended.
    Extract32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// Register supplying the low half of the shifted pair (`Wn`).
        rn: u8,
        /// Register supplying the high half of the shifted pair (`Wm`).
        rm: u8,
        /// Bit position the pair is shifted right by, in `0..=31`.
        lsb: u8,
    },
    /// `MOV Xd, XZR` alias (`ORR Xd, XZR, XZR`), which clears the register.
    MovZero {
        /// Destination register (`Xd`).
        rd: u8,
    },
    /// `MOV Xd, Xm` alias (`ORR Xd, XZR, Xm`).
    MovRegister {
        /// Destination register (`Xd`).
        rd: u8,
        /// Source register (`Xm`).
        rm: u8,
    },
    /// `MOVZ Xd, #imm16, LSL #shift`.
    MovImmediate {
        /// Destination register (`Xd`).
        rd: u8,
        /// Zero-extended and shifted immediate value.
        immediate: u64,
    },
    /// `MOVK Xd, #imm16, LSL #shift`.
    MovKeep {
        /// Destination register (`Xd`).
        rd: u8,
        /// 16-bit immediate value.
        immediate: u64,
        /// Shift amount in bits.
        shift: u8,
    },
    /// `MOVZ Wd, #imm16, LSL #shift` (32-bit wide move, zero-extended).
    MovImmediate32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// Zero-extended 32-bit immediate value.
        immediate: u64,
    },
    /// `MOVK Wd, #imm16, LSL #shift` (32-bit wide move, zero-extended).
    MovKeep32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// 16-bit immediate value.
        immediate: u64,
        /// Shift amount in bits.
        shift: u8,
    },
    /// `AND Xd, Xn, Xm, shift #amount` (64-bit, shifted register).
    And {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Second source register (`Xm`).
        rm: u8,
        /// Shift applied to `Xm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
        /// Invert the second source before the operation (`BIC`, `ORN`, `EON`).
        ///
        /// One bit in the encoding, `N`, and the whole difference between the
        /// two halves of the group: `orn x11, xzr, x9` is a register NOT.
        invert: bool,
    },
    /// `ORR Xd, Xn, Xm, shift #amount` (64-bit, shifted register).
    Orr {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Second source register (`Xm`).
        rm: u8,
        /// Shift applied to `Xm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
        /// Invert the second source before the operation (`BIC`, `ORN`, `EON`).
        ///
        /// One bit in the encoding, `N`, and the whole difference between the
        /// two halves of the group: `orn x11, xzr, x9` is a register NOT.
        invert: bool,
    },
    /// `EOR Xd, Xn, Xm, shift #amount` (64-bit, shifted register).
    Eor {
        /// Destination register (`Xd`).
        rd: u8,
        /// First source register (`Xn`).
        rn: u8,
        /// Second source register (`Xm`).
        rm: u8,
        /// Shift applied to `Xm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
        /// Invert the second source before the operation (`BIC`, `ORN`, `EON`).
        ///
        /// One bit in the encoding, `N`, and the whole difference between the
        /// two halves of the group: `orn x11, xzr, x9` is a register NOT.
        invert: bool,
    },
    /// `AND Wd, Wn, Wm, shift #amount` (32-bit, shifted register).
    And32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Second source register (`Wm`).
        rm: u8,
        /// Shift applied to `Wm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
        /// Invert the second source before the operation (`BIC`, `ORN`, `EON`).
        ///
        /// One bit in the encoding, `N`, and the whole difference between the
        /// two halves of the group: `orn x11, xzr, x9` is a register NOT.
        invert: bool,
    },
    /// `ORR Wd, Wn, Wm, shift #amount` (32-bit, shifted register).
    Orr32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Second source register (`Wm`).
        rm: u8,
        /// Shift applied to `Wm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
        /// Invert the second source before the operation (`BIC`, `ORN`, `EON`).
        ///
        /// One bit in the encoding, `N`, and the whole difference between the
        /// two halves of the group: `orn x11, xzr, x9` is a register NOT.
        invert: bool,
    },
    /// `EOR Wd, Wn, Wm, shift #amount` (32-bit, shifted register).
    Eor32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Second source register (`Wm`).
        rm: u8,
        /// Shift applied to `Wm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
        /// Invert the second source before the operation (`BIC`, `ORN`, `EON`).
        ///
        /// One bit in the encoding, `N`, and the whole difference between the
        /// two halves of the group: `orn x11, xzr, x9` is a register NOT.
        invert: bool,
    },
    /// `MOV Wd, Wm` (encoded as `ORR Wd, WZR, Wm`).
    MovRegister32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// Source register (`Wm`).
        rm: u8,
    },
    /// `ADD Wd, Wn, Wm, shift #amount` (32-bit, shifted register).
    AddShifted32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Second source register (`Wm`).
        rm: u8,
        /// Shift applied to `Wm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `SUB Wd, Wn, Wm, shift #amount` (32-bit, shifted register).
    SubShifted32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// First source register (`Wn`).
        rn: u8,
        /// Second source register (`Wm`).
        rm: u8,
        /// Shift applied to `Wm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `CMP Wn, Wm, shift #amount` (encoded as `SUBS WZR, Wn, Wm`).
    CompareRegister32 {
        /// First source register (`Wn`).
        rn: u8,
        /// Second source register (`Wm`).
        rm: u8,
        /// Shift applied to `Wm`.
        shift: Shift,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `LSL Xd, Xn, #amount` immediate logical shift left.
    Lsl {
        /// Destination register (`Xd`).
        rd: u8,
        /// Source register (`Xn`).
        rn: u8,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `LSL Xd, Xn, Xm` variable logical shift left.
    VariableShift {
        /// Destination register (`Xd`/`Wd`).
        rd: u8,
        /// Source register (`Xn`/`Wn`).
        rn: u8,
        /// Shift amount register (`Xm`/`Wm`).
        rm: u8,
        /// Which of the four shifts this is.
        op: Shift,
        /// `true` for the 64-bit form (`sf`), `false` for the 32-bit one.
        wide: bool,
    },
    /// `UDIV`/`SDIV`: integer division, both widths.
    ///
    /// Neither form traps on a zero divisor: both answer zero. The signed form
    /// also answers the dividend itself for the most negative value divided by
    /// -1, which is the one quotient that does not fit its width and the one
    /// case a host `idiv` faults on.
    Divide {
        /// Destination register (`Xd`/`Wd`).
        rd: u8,
        /// Dividend (`Xn`/`Wn`).
        rn: u8,
        /// Divisor (`Xm`/`Wm`).
        rm: u8,
        /// `SDIV` when set, `UDIV` when clear.
        signed: bool,
        /// `true` for the 64-bit form (`sf`), `false` for the 32-bit one.
        wide: bool,
    },
    /// `LSR Xd, Xn, #amount` immediate logical shift right.
    Lsr {
        /// Destination register (`Xd`).
        rd: u8,
        /// Source register (`Xn`).
        rn: u8,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `ASR Xd, Xn, #amount` immediate arithmetic shift right.
    Asr {
        /// Destination register (`Xd`).
        rd: u8,
        /// Source register (`Xn`).
        rn: u8,
        /// Shift amount in bits.
        amount: u8,
    },
    /// `CMP Xn, Xm` (encoded as `SUBS XZR, Xn, Xm`).
    CompareRegister {
        /// First source register (`Xn`).
        rn: u8,
        /// Second source register (`Xm`).
        rm: u8,
    },
    /// `CMP Xn, #immediate`: `SUBS XZR, Xn, #imm` or `ADDS XZR, Xn, #imm`.
    CompareImmediate {
        /// Source register (`Xn`).
        rn: u8,
        /// Unsigned immediate (optionally shifted left by 12).
        immediate: u64,
        /// Which flag-setting operation the encoding names.
        operation: CompareOperation,
    },
    /// `CMP Wn, #imm12{, LSL #12}`: `SUBS WZR, Wn, #imm` or `ADDS WZR, Wn, #imm`.
    CompareImmediate32 {
        /// Source register (`Wn`).
        rn: u8,
        /// Unsigned immediate (optionally shifted left by 12).
        immediate: u64,
        /// Which flag-setting operation the encoding names.
        operation: CompareOperation,
    },
    /// `B` unconditional branch by a signed byte displacement.
    Branch {
        /// Signed displacement in bytes relative to the current instruction.
        displacement: i64,
    },
    /// `B.cond` conditional branch by a signed byte displacement.
    BranchCondition {
        /// Condition under which the branch is taken.
        condition: Condition,
        /// Signed displacement in bytes relative to the current instruction.
        displacement: i64,
    },
    /// `CBZ`/`CBNZ` compare-and-branch on a register.
    CompareBranch {
        /// Register tested (`Xt`).
        rt: u8,
        /// `true` for `CBNZ`, `false` for `CBZ`.
        nonzero: bool,
        /// Signed displacement in bytes relative to the current instruction.
        displacement: i64,
    },
    /// 32-bit `CBZ`/`CBNZ` (`Wt`), which test only the low word.
    CompareBranch32 {
        /// Register tested (`Wt`).
        rt: u8,
        /// `true` for `CBNZ`, `false` for `CBZ`.
        nonzero: bool,
        /// Signed displacement in bytes relative to the current instruction.
        displacement: i64,
    },
    /// `TBZ`/`TBNZ` test one bit of a register and branch on its value.
    TestBitBranch {
        /// Register tested (`Xt`).
        rt: u8,
        /// Bit position `0..=63`.
        bit: u8,
        /// `true` for `TBNZ`, `false` for `TBZ`.
        nonzero: bool,
        /// Signed displacement in bytes relative to the current instruction.
        displacement: i64,
    },
    /// `BL` branch with link by a signed byte displacement.
    BranchLink {
        /// Signed displacement in bytes relative to the current instruction.
        displacement: i64,
    },
    /// `BR Xn`: branch to the address held in a register.
    BranchRegister {
        /// Register holding the target address (`Xn`).
        rn: u8,
    },
    /// `BLR Xn`: branch with link to the address held in a register.
    BranchLinkRegister {
        /// Register holding the target address (`Xn`).
        rn: u8,
    },
    /// `LDR Xt, [Xn, #offset]` unsigned-offset load.
    Load {
        /// Destination register (`Xt`).
        rt: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Signed byte offset from the base register.
        offset: i64,
    },
    /// `STR Xt, [Xn, #offset]` unsigned-offset store.
    Store {
        /// Source register (`Xt`).
        rt: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Signed byte offset from the base register.
        offset: i64,
    },
    /// `LDRB`/`LDRH`/`LDR Wt` unsigned-offset load of a byte, halfword, or word.
    LoadSized {
        /// Destination register (`Wt`).
        rt: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Unsigned byte offset from the base register.
        offset: i64,
        /// Access width in bytes (1, 2, 4 or 8).
        width: u8,
        /// `true` for the sign-extending loads (`LDRSB`, `LDRSH`, `LDRSW`),
        /// which fill the destination from the loaded value's top bit.
        signed: bool,
    },
    /// `STRB`/`STRH`/`STR Wt` unsigned-offset store of a byte, halfword, or word.
    StoreSized {
        /// Source register (`Wt`).
        rt: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Unsigned byte offset from the base register.
        offset: i64,
        /// Access width in bytes (1, 2, or 4).
        width: u8,
    },
    /// `MOVI`/`MVNI` against a modified immediate, both register widths.
    VectorModifiedImmediate {
        /// Destination vector register.
        rd: u8,
        /// Whether the 128-bit form was decoded; the 64-bit form zeroes the
        /// upper half.
        q: bool,
        /// The expanded pattern, which both halves take in the 128-bit form.
        pattern: u64,
    },
    /// `LDR`/`STR` with a register offset: `Rt, [Xn, Xm{, extend}{, lsl #s}]`.
    LoadStoreRegisterOffset {
        /// Data register (`Rt`).
        rt: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Index register (`Xm`).
        rm: u8,
        /// Access width in bytes (1, 2, 4, or 8).
        width: u8,
        /// How the index register is extended.
        extend: IndexExtend,
        /// Shift the index left by the access size (`S` bit).
        scale: bool,
        /// `true` for a load, `false` for a store.
        load: bool,
        /// Sign-extend the loaded value from the access width.
        signed: bool,
        /// Sign-extend to 32 bits rather than 64: `ldrsh w0` against
        /// `ldrsh x0`, which the encoding separates by `opc`.
        narrow: bool,
        /// Write the address back to the base register after the access
        /// (`LDR Xt, [Xn], Xm`).
        post_index: bool,
    },
    /// Unscaled or indexed single-register load/store.
    LoadStoreIndexed {
        /// Data register (`Xt`).
        rt: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Signed byte offset from the base register.
        offset: i64,
        /// `true` for a load, `false` for a store.
        load: bool,
        /// Addressing mode (offset, pre-index, or post-index).
        mode: AddressMode,
        /// Access width in bytes: 1, 2, 4 or 8.
        width: u8,
        /// `true` for `LDURSB`/`LDURSH`/`LDURSW`, which sign-extend what they
        /// load to the destination register's width.
        signed: bool,
    },
    /// The widening multiply-add: `SMADDL`/`SMSUBL` and `UMADDL`/`UMSUBL`.
    ///
    /// The low 32 bits of both operands are multiplied at 32 bits and the
    /// product is extended to 64 before it is accumulated, which is the whole
    /// difference from `MADD`. `SMULL` is `SMADDL` with `Ra` = 31, and that is
    /// the word the image runs.
    MultiplyLong {
        /// Destination register (`Xd`).
        rd: u8,
        /// First multiplicand (`Wn`).
        rn: u8,
        /// Second multiplicand (`Wm`).
        rm: u8,
        /// Accumulator (`Xa`), 31 for the zero register.
        ra: u8,
        /// `true` for the subtracting forms.
        subtract: bool,
        /// `true` for the signed pair, `false` for the unsigned one.
        signed: bool,
    },
    /// `LDXR` and `LDAXR`: the load that takes the guest's exclusive monitor.
    LoadExclusive {
        /// Destination register (`Rt`).
        rt: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Access width in bytes: 1, 2, 4 or 8.
        width: u8,
    },
    /// `STXR` and `STLXR`: the store that lands only while the monitor is held
    /// on its address, and reports in `Rs` whether it did.
    StoreExclusive {
        /// Status register (`Rs`): zero when the store landed, one when it did
        /// not.
        rs: u8,
        /// Value register (`Rt`).
        rt: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Access width in bytes: 1, 2, 4 or 8.
        width: u8,
    },
    /// `CAS`: compare and swap, the 64-bit atomic musl's lazy init uses.
    ///
    /// One thread cannot contend, so the ordering bits are hints that change
    /// nothing here; what the instruction means is: load the word, compare it
    /// with `rs`, store `rt` if they match, and leave the loaded value in `rs`
    /// if they do not.
    CompareAndSwap {
        /// The expected value, and where a mismatched load is written back.
        rs: u8,
        /// The value stored when the comparison matches.
        rt: u8,
        /// The address.
        rn: u8,
        /// `true` for the 64-bit form.
        wide: bool,
    },
    /// The data-processing (1 source) operations, which share one encoding and
    /// differ only in the opcode field: `RBIT`, `REV16`, `REV`/`REV32`, `CLZ`
    /// and `CLS`.
    OneSource {
        /// The destination register (`Rd`).
        rd: u8,
        /// The source register (`Rn`).
        rn: u8,
        /// Which of the group's operations this word encodes.
        operation: OneSourceOperation,
        /// `true` for the 64-bit form.
        wide: bool,
    },
    /// `SWP <Ws>, <Wt>, [<Xn|SP>]`: atomically swap a register with memory.
    ///
    /// The value in `Rs` is stored and the old memory value is returned in `Rt`.
    /// The acquire and release bits are hints at one thread - there is no other
    /// thread to order against - so they change nothing here.
    Swap {
        /// The value written to memory (`Rs`).
        rs: u8,
        /// The register that receives the old memory value (`Rt`).
        rt: u8,
        /// The address (`Xn` or `SP`).
        rn: u8,
        /// Width in bytes: 1, 2, 4 or 8.
        width: u8,
    },
    /// `SBFM`/`BFM`/`UBFM`: the bitfield family.
    ///
    /// One encoding, three operations: the field is the source rotated right by
    /// `immr` and masked to `imms + 1` bits, and the operation decides what
    /// happens to it - sign-extended into the destination, zero-extended into
    /// it, or inserted into the destination's low bits keeping the rest.
    Bitfield {
        /// Destination register (`Rd`).
        rd: u8,
        /// Source register (`Rn`).
        rn: u8,
        /// Right rotation applied before the field is taken.
        immr: u8,
        /// Highest bit of the field.
        imms: u8,
        /// Which of the three operations this is.
        op: BitfieldOperation,
        /// `true` for the 64-bit form (`sf`), `false` for the 32-bit one.
        wide: bool,
    },
    /// `MSR <system register>, Xt`: write a guest-visible system register.
    ///
    /// Only the thread pointers are writable here, because they are the guest's
    /// own state: musl sets one in `__set_thread_area` before anything touches
    /// thread-local storage, and a guest whose write were dropped would work
    /// until the first access that read the engine's copy instead.
    WriteSystemRegister {
        /// The register whose value is written.
        rt: u8,
        /// The system register written.
        register: SystemRegister,
    },
    /// `DC ZVA, Xt`: zero the cache line that holds `Xt`'s address.
    ///
    /// `memset` uses it to zero a block, so what it clears has to be the line
    /// size the guest was told by `CTR_EL0` and `DCZID_EL0` - see
    /// [`CACHE_LINE_BYTES`].
    DataCacheZero {
        /// The register holding the address whose line is zeroed.
        rt: u8,
    },
    /// `CCMN`/`CCMP` with a register operand: compare, conditionally.
    ///
    /// When `condition` holds the flags come from `Rn + Rm` (or `Rn - Rm` for
    /// the compare form); when it does not they take `nzcv` unchanged. The
    /// flags are written either way, which is what makes this a flag-setting
    /// instruction and not a branch.
    ConditionalCompare {
        /// First operand register (`Rn`).
        rn: u8,
        /// Second operand register (`Rm`).
        rm: u8,
        /// The condition the comparison is made under.
        cond: Condition,
        /// The flags taken when the condition does not hold.
        nzcv: u8,
        /// `true` for `CCMP`, which subtracts, and `false` for `CCMN`, which
        /// adds. This is bit 30 of the encoding, and the name says what the
        /// instruction does rather than what it is called: the previous field
        /// name, `negate`, described the opposite of the bit it read.
        subtract: bool,
        /// `true` when the second operand is the five-bit immediate in `rm`.
        immediate: bool,
        /// Whether the 64-bit form was decoded.
        wide: bool,
    },
    /// `LDP`/`STP` of a pair of vector registers.
    ///
    /// The width comes from `opc`: `00` is the 32-bit S form, `01` the 64-bit D
    /// form and `10` the 128-bit Q form. `opc` `11` is unallocated, and the
    /// census's class - bits 31..21 all `10101101000` - is the Q one.
    VectorLoadStorePair {
        /// First vector register (`Rt`).
        rt: u8,
        /// Second vector register (`Rt2`).
        rt2: u8,
        /// Base address register (`Xn` or `SP`).
        rn: u8,
        /// Signed byte offset from the base, already scaled by the width.
        offset: i64,
        /// `true` for a load, `false` for a store.
        load: bool,
        /// Addressing mode (offset, pre-index, or post-index).
        mode: AddressMode,
        /// Access width in bytes for each register: 4, 8 or 16.
        width: u8,
    },
    /// `LDP`/`STP` pair load/store with offset or indexing.
    LoadStorePair {
        /// First data register (`Rt`).
        rt: u8,
        /// Second data register (`Rt2`).
        rt2: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Signed byte offset from the base register.
        offset: i64,
        /// `true` for a load, `false` for a store.
        load: bool,
        /// Addressing mode (offset, pre-index, or post-index).
        mode: AddressMode,
        /// Access width in bytes for each register: 4 or 8. A 32-bit load
        /// writes the 64-bit register zero-extended, as every 32-bit load does.
        width: u8,
    },
    /// `LDPSW Xt, Xt2, [Xn, #offset]`: a pair of 32-bit loads, each
    /// **sign-extended** into its 64-bit destination. The pair family's `opc`
    /// 0b01, which is a load and has no store form.
    LoadStorePairSigned {
        /// First destination register (`Rt`).
        rt: u8,
        /// Second destination register (`Rt2`).
        rt2: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Signed byte offset from the base register.
        offset: i64,
        /// Addressing mode (offset, pre-index, or post-index).
        mode: AddressMode,
    },
    /// `RET X30`.
    Return,
    /// `LDR <T>t, [Xn, #offset]` / `STR <T>t, [Xn, #offset]`: a vector register
    /// moved to or from guest memory at an offset.
    ///
    /// Two encodings produce this instruction and they differ only in how the
    /// offset is carried: the unsigned-immediate form scales `imm12` by the
    /// access width, and the unscaled form carries a signed `imm9` that is a
    /// byte offset with no scaling. Neither writes the base back, so the offset
    /// below is already a byte offset and the lowering is the same for both.
    VectorLoadStore {
        /// The vector register.
        rt: u8,
        /// Base address register (`Xn`).
        rn: u8,
        /// Unsigned byte offset from the base.
        offset: i64,
        /// `true` for a load, `false` for a store.
        load: bool,
        /// Access width in bytes: 1 (B), 2 (H), 4 (S), 8 (D) or 16 (Q).
        width: u8,
    },
    /// `LDR <T>t, [Xn, Xm{, extend}{, lsl #s}]` / `STR <T>t, [...]`: a vector
    /// register moved to or from memory at an address built from a base and an
    /// index register.
    ///
    /// The index is a general-purpose register and `31` is `xzr`, which the
    /// architecture defines as a zero offset rather than as a real register:
    /// reading it as one gives a plausible address built from a register that
    /// holds nothing.
    VectorLoadStoreRegisterOffset {
        /// Destination or source register (`Rt`).
        rt: u8,
        /// Base register (`Rn`).
        rn: u8,
        /// Index register (`Rm`), `31` for `xzr`.
        rm: u8,
        /// Access width in bytes: 1, 2, 4, 8 or 16.
        width: u8,
        /// `true` for a load, `false` for a store.
        load: bool,
        /// How the index is extended to 64 bits.
        extend: IndexExtend,
        /// Bits to shift the index left: `log2(width)` when the `S` bit is set,
        /// zero otherwise. The shift applies to the **index**, not the base.
        shift: u8,
    },
    /// `LD1 {Vt.16B}, [Xn], #16`: load one sixteen-byte structure and advance
    /// the base by sixteen when the encoding says so.
    ///
    /// The two forms are `LD1 {Vt.16B}, [Xn]` and `LD1 {Vt.16B}, [Xn], #16`,
    /// which differ in one bit: bit 23 is the writeback, and a decoder that
    /// reads the plain form as the post-index one advances the base sixteen
    /// bytes the program never asked it to advance. That is silent in a body
    /// that drops the base afterwards and wrong in one that reuses it as the
    /// aligned base of a loop, which is what glibc's `strchr` does.
    ///
    /// The rest of the family - other arrangements, more than one register, and
    /// the offset forms - move different numbers of bytes into different lanes,
    /// and a wrong arrangement here is a plausible wrong value rather than a
    /// fault, so each stays refused until it has its own test.
    VectorLoadStructure {
        /// The vector register the sixteen bytes land in.
        rt: u8,
        /// Base address register (`Xn` or `SP`).
        rn: u8,
        /// Bytes moved.
        bytes: u8,
        /// Whether the encoding writes the advanced base back (`[Xn], #16`) or
        /// leaves the base alone (`[Xn]`).
        writeback: bool,
        /// For the post-index form, the register whose value the base advances
        /// by (`[Xn], Xm`), or `None` when the encoding advances by the fixed
        /// amount in `bytes`. The manual's two encodings are "No offset" and
        /// "Post-index", and the post-index one is immediate when `Rm` is 31 and
        /// a register otherwise.
        index: Option<u8>,
    },
    /// `LD1 {Vt.16B, Vt2.16B}, [Xn]`: two sixteen-byte structures into two
    /// consecutive vector registers.
    ///
    /// The second register is carried explicitly rather than left for a lowering
    /// to infer: the encoding names it as `Rt + 1` modulo 32, and a decoder that
    /// silently wrapped to zero would load `V0` instead of `V31` for `Rt = 31`.
    VectorLoadStructurePair {
        /// The first vector register, `Rt`.
        rt: u8,
        /// The second vector register, `Rt + 1` modulo 32.
        rt2: u8,
        /// Base address register (`Xn` or `SP`).
        rn: u8,
        /// Whether the encoding writes the advanced base back (`[Xn], #32`).
        writeback: bool,
        /// For the post-index form, the register the base advances by.
        index: Option<u8>,
    },
    /// `LDADD` and its acquire, release and acquire-release forms: an atomic
    /// read-modify-write of one 32- or 64-bit value in guest memory.
    ///
    /// The guest has one thread, so this is lowered as a load, an addition and a
    /// store, and the ordering bits are carried but order nothing - there is no
    /// second thread to order against. That is exact under this model and wrong
    /// under any other: a thread model invalidates this lowering, and that is
    /// the sentence to read before reusing it.
    AtomicLoadAdd {
        /// Destination register, written with the value found in memory.
        rt: u8,
        /// Base register holding the address.
        rn: u8,
        /// Register holding the addend.
        rs: u8,
        /// 4 or 8 bytes.
        width: u8,
        /// Acquire ordering, carried for the record and ordered against nothing.
        acquire: bool,
        /// Release ordering, carried for the record and ordered against nothing.
        release: bool,
    },
    /// `CMEQ Vd.<T>, Vn.<T>, #0`: every lane becomes all ones where the source
    /// lane is zero and all zeros where it is not.
    ///
    /// Both arrangements decode: `Q` is the difference between the 16-byte and
    /// the 8-byte form, and a 64-bit arrangement zeroes the upper half of the
    /// destination. The 32-bit and 64-bit lanes are refused until each has its
    /// own lowering, so this carries the arrangement and not a lane size.
    VectorCompareZero {
        /// Destination vector register.
        rd: u8,
        /// Source vector register.
        rn: u8,
        /// `true` for the 128-bit form, `false` for the 64-bit one.
        q: bool,
    },
    /// A 128-bit vector load or store whose base register moves.
    ///
    /// Pre-index is the order that matters: the base is written with the
    /// accessed address first and the load reads from it second, which is the
    /// opposite of `LD1`'s post-index. A lowering that swapped them would load
    /// from the old address and leave the base at the new one, and every later
    /// access in the body would be a whole vector out.
    VectorWriteback {
        /// The vector register the sixteen bytes move through.
        rt: u8,
        /// Base address register (`Xn` or `SP`).
        rn: u8,
        /// Signed byte offset from the base.
        offset: i64,
        /// True for the store, false for the load.
        store: bool,
        /// True for post-index, where the base moves after the access.
        post: bool,
    },
    /// `SHRN Vd.8B, Vn.8H, #shift`: shift each 16-bit lane right and keep the
    /// low eight bits, then clear the upper half of the destination.
    NarrowShift {
        /// Destination vector register, the narrow side.
        rd: u8,
        /// Source vector register, the wide side.
        rn: u8,
        /// Bits to shift right, 1 to 8.
        shift: u8,
    },
    /// `ADDHN`/`SUBHN`/`RADDHN`/`RSUBHN`: add or subtract two vectors at twice
    /// the destination's element width and keep the high half of the result,
    /// narrowed into the destination's elements.
    ///
    /// The source is always a full 128-bit register: `ADDHN Vd.8B, Vn.8H, Vm.8H`
    /// reads eight halfwords and writes eight bytes, and the `2` form of each
    /// mnemonic writes the upper half of the destination instead of the lower
    /// one. Both read the whole source, so `q` selects where the result goes and
    /// not what is read - the mistake that would make `ADDHN2` read the wrong
    /// half of its inputs.
    NarrowArithmetic {
        /// Destination vector register, the narrow side.
        rd: u8,
        /// First source vector register, the wide side.
        rn: u8,
        /// Second source vector register, the wide side.
        rm: u8,
        /// `true` for the `ADDHN2`-style form: the result lands in the upper
        /// half of the destination and the lower half is left alone. `false`
        /// writes the lower half and clears the upper.
        q: bool,
        /// Destination element size in bytes: 1, 2 or 4. The source elements
        /// are twice this, and `size` 11 is a reserved row the decoder refuses.
        size: u8,
        /// `true` for `SUBHN`/`RSUBHN`, `false` for `ADDHN`/`RADDHN`.
        subtract: bool,
        /// `true` for the rounding forms, which add `1 << (element bits - 1)`
        /// before the shift.
        round: bool,
    },
    /// `DUP Vd.<T>, Vn.<T>[index]`: broadcast one element of a vector register
    /// into every lane of the destination. This is how a memset gets its fill
    /// byte into all sixteen lanes.
    VectorDuplicate {
        /// Destination register (`Vd`).
        rd: u8,
        /// Source register (`Rn`).
        rn: u8,
        /// `true` for the 128-bit form, `false` for the 64-bit one.
        q: bool,
        /// Element size in bytes: 1, 2, 4 or 8.
        size: u8,
        /// Which element of the source is broadcast.
        index: u8,
    },
    /// `DUP Vd.<T>, Wn`: the general-register form of the same broadcast.
    ///
    /// The one difference that matters is where the value comes from: this form
    /// reads a `W` (or `X`) register, not a vector lane. The decoder read `Rn`
    /// as a vector register for both forms, which splatted an uninitialised
    /// register and made `strchr` answer the terminator for every needle.
    VectorDuplicateGeneral {
        /// Destination register (`Vd`).
        rd: u8,
        /// Source register (`Rn`), a general-purpose one.
        rn: u8,
        /// `true` for the 128-bit form, `false` for the 64-bit one.
        q: bool,
        /// Element size in bytes: 1, 2, 4 or 8.
        size: u8,
    },
    /// An Advanced SIMD "three same" integer operation: one opcode, two source
    /// vector registers and a destination, element-wise.
    VectorThreeSame {
        /// Destination register (`Vd`).
        rd: u8,
        /// First source register (`Vn`).
        rn: u8,
        /// Second source register (`Vm`).
        rm: u8,
        /// `true` for the 128-bit form, `false` for the 64-bit one.
        q: bool,
        /// Element size in bytes: 1, 2, 4 or 8.
        size: u8,
        /// Which operation.
        op: VectorOperation,
    },
    /// `EXT Vd, Vn, Vm, #imm`: the window of `Q`-sized bytes that starts at byte
    /// `imm` of the concatenation of the two sources.
    ///
    /// It shares the three-same encoding with bit 21 clear, and the low four
    /// bits of the opcode field are its immediate: an `ext` with `imm4` 3
    /// presents as `(u=1, opcode=3, size=0)`, which the three-same table maps to
    /// EOR. The field that separates them is bit 21, so the decoder reads it
    /// before the table does - an instruction decoded as a plausible neighbour
    /// runs and computes something, which is worse than a refusal.
    VectorExtract {
        /// Destination register (`Vd`).
        rd: u8,
        /// First source register (`Vn`), the low half of the window's input.
        rn: u8,
        /// Second source register (`Vm`), the high half.
        rm: u8,
        /// `true` for the 128-bit form, `false` for the 64-bit one.
        q: bool,
        /// Byte offset into the concatenation of the two sources.
        imm4: u8,
    },
    /// A scalar floating-point arithmetic operation: `fadd`, `fsub`, `fmul` or
    /// `fdiv`, at either precision.
    ///
    /// The single and the double rows share a layout and differ only in `type`,
    /// so the precision travels in the variant instead of being inferred from a
    /// bit downstream: a lowering that took a single row for a double would read
    /// eight bytes of a register whose top four are zero and compute from the
    /// wrong number, with no fault to say so.
    FpArithmetic {
        /// Destination register: an `S` when `double` is false, a `D` when it is
        /// true.
        rd: u8,
        /// First source register, of the same width.
        rn: u8,
        /// Second source register, of the same width.
        rm: u8,
        /// Which of the four operations.
        op: FpArithmeticOperation,
        /// True for the `D` row, false for the `S` row.
        double: bool,
    },
    /// A scalar conversion between an integer and a double: `scvtf`, `ucvtf`,
    /// `fcvtzs` or `fcvtzu`.
    ///
    /// Which register file `rd` and `rn` name follows from the direction: an
    /// integer-to-double conversion reads a general-purpose register and writes
    /// a vector one, and the other direction is the reverse. The variant says
    /// which, because the field is a register number either way.
    FpConvert {
        /// Destination: a `D` register for `scvtf`/`ucvtf`, a general-purpose
        /// register for `fcvtzs`/`fcvtzu`.
        rd: u8,
        /// Source, by the same rule.
        rn: u8,
        /// Which of the four conversions.
        op: FpConvertOperation,
        /// True for the 64-bit integer row (`sf` 1), false for the 32-bit one.
        wide: bool,
    },
    /// `fcvt` between the two floating-point formats: a value converted from
    /// single to double or from double to single.
    ///
    /// This is a row of its own and not a width of the rows around it. It sits
    /// in the one-source group, where `type` names the source precision and the
    /// opcode names the destination, and each of the two valid combinations is
    /// one direction: opcode 4 with `type` 01 is a single destination, opcode 5
    /// with `type` 00 is a double one. The other two combinations are
    /// unallocated, and the half-precision rows are refused with the rest of
    /// `type` 11.
    FpConvertFormat {
        /// Destination register, an `S` or a `D` by `to_double`.
        rd: u8,
        /// Source register, of the other width.
        rn: u8,
        /// True when the destination is a `D` register (single to double),
        /// false when it is an `S` register (double to single).
        to_double: bool,
    },
    /// `fmov` with an immediate: the eight-bit encoding expanded to a value.
    ///
    /// This is the one `fmov` row that is not a move between register files: the
    /// immediate is a small float encoding, not an integer, and the expansion is
    /// the architecture's, so the value is computed here and carried in the
    /// variant rather than being expanded twice and possibly twice differently.
    FpMoveImmediate {
        /// Destination register, an `S` or a `D` by `double`.
        rd: u8,
        /// The value the eight-bit encoding expands to, as raw bits: the low 32
        /// bits of a `u64` for the `S` row.
        value: u64,
        /// True for the `D` row, false for the `S` row.
        double: bool,
    },
    /// `fcsel`: a conditional select between two `D` registers.
    ///
    /// The select is on the value's bits, not on the number: `fcsel` moves the
    /// eight bytes of whichever source the condition picks, so `-0.0` and a NaN
    /// payload travel unchanged.
    FpConditionalSelect {
        /// Destination register, an `S` or a `D` by `double`.
        rd: u8,
        /// Source taken when the condition holds.
        rn: u8,
        /// Source taken when it does not.
        rm: u8,
        /// The condition, read from the guest's flags.
        condition: Condition,
        /// True for the `D` row, false for the `S` row.
        double: bool,
    },
    /// `fcmp` or `fcmpe` on a `D` register against another `D` register or
    /// against zero: the comparison sets the condition flags, and the two
    /// encodings differ only in whether a quiet NaN raises the invalid
    /// exception, which this emulator does not model.
    FpCompare {
        /// The `D` register compared.
        rn: u8,
        /// The `D` register compared against, zero for the `#0.0` form.
        rm: u8,
        /// True for the `#0.0` form, where no register is named.
        with_zero: bool,
        /// True for `fcmpe`, the signaling form.
        signaling: bool,
    },
    /// `fneg` or `fabs` on a `D` register: a sign-bit operation, not an
    /// arithmetic one.
    /// `fneg` or `fabs`: a sign-bit operation, not an arithmetic one.
    FpNegate {
        /// Destination register, an `S` or a `D` by `double`.
        rd: u8,
        /// Source register, of the same width.
        rn: u8,
        /// True for `fabs`, false for `fneg`.
        absolute: bool,
        /// True for the `D` row, false for the `S` row.
        double: bool,
    },
    /// `FMOV` between the floating-point register file and a general-purpose
    /// register, or between two floating-point registers.
    ///
    /// There is one register file: an `S` register is bytes 0..4 of its `V`
    /// register, a `D` register 0..8, and the 128-bit register is all sixteen
    /// bytes. A write narrower than the register zeroes the bytes above it,
    /// which is the rule a scalar load already follows.
    ///
    /// Which file each field names is carried by `form`, not inferred here:
    /// both fields are register numbers and both are in range for either file,
    /// so nothing about the value of `rd` or `rn` says which file they address.
    FpMove {
        /// Destination field: a vector register index when the destination is a
        /// floating-point register, a general-purpose register index otherwise.
        rd: u8,
        /// Source field, by the same rule.
        rn: u8,
        /// Which register files the two fields name, and where the value lands.
        form: FpMoveForm,
        /// Width in bytes: 4 for an `S` register, 8 for a `D` register.
        width: u8,
    },
    /// `ADR Xd, label`: load the byte address of a PC-relative label.
    Adr {
        /// Destination register (`Xd`). The stack pointer is not a legal
        /// destination for this instruction.
        rd: u8,
        /// Signed byte offset from this instruction to the label.
        immediate: i64,
    },
    /// `ADRP Xd, label`: load the 4 KiB page address of a PC-relative label.
    Adrp {
        /// Destination register (`Xd`).
        rd: u8,
        /// Signed page offset in bytes, already shifted left by 12.
        immediate: i64,
    },
    /// `MRS Xt, <systemreg>`: read a system register into a general-purpose
    /// register.
    ReadSystemRegister {
        /// Destination register (`Xt`).
        rd: u8,
        /// Register read.
        register: SystemRegister,
    },
    /// `CSEL Xd, Xn, Xm, cond` and its `CSINC`/`CSINV`/`CSNEG` variants
    /// (64-bit conditional select, no flags).
    ConditionalSelect {
        /// Destination register (`Xd`).
        rd: u8,
        /// Register written when the condition holds (`Xn`).
        rn: u8,
        /// Register the false-side value is derived from (`Xm`).
        rm: u8,
        /// Condition that selects the true side.
        condition: Condition,
        /// Which conditional select this is.
        op: SelectOp,
    },
    /// `CSEL Wd, Wn, Wm, cond` and its `CSINC`/`CSINV`/`CSNEG` variants
    /// (32-bit conditional select; the result is zero-extended).
    ConditionalSelect32 {
        /// Destination register (`Wd`).
        rd: u8,
        /// Register written when the condition holds (`Wn`).
        rn: u8,
        /// Register the false-side value is derived from (`Wm`).
        rm: u8,
        /// Condition that selects the true side.
        condition: Condition,
        /// Which conditional select this is.
        op: SelectOp,
    },
    /// `ADD`/`SUB` with an extended register operand, both widths.
    ///
    /// The second operand is widened from a narrower width and then shifted,
    /// which is how `add x2, x2, w1, sxtw #3` and `subs xzr, x2, w0, sxtw`
    /// reach the engine. With `S` set every field of 31 is the zero register and
    /// the destination is discarded; with `S` clear and the 64-bit form, `Rn`
    /// and `Rd` are the stack pointer.
    ExtendedArithmetic {
        /// Destination register.
        rd: u8,
        /// First source register.
        rn: u8,
        /// Register whose low bits are extended.
        rm: u8,
        /// How the operand is widened.
        option: Extend,
        /// Left shift applied after the extension, 0 to 4.
        amount: u8,
        /// `SUB` when set, `ADD` when clear.
        subtract: bool,
        /// Whether the form sets the flags, which is also what makes 31 the
        /// zero register in every position.
        set_flags: bool,
        /// Whether the 64-bit form was decoded.
        wide: bool,
    },
    /// `SVC #imm`, `BRK #imm` or `HLT #imm`: an exception the guest raises.
    Exception {
        /// Which of the three this is.
        kind: ExceptionKind,
        /// The 16-bit immediate the encoding carries.
        immediate: u16,
    },
}
/// How the extended-register forms widen their second operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extend {
    /// Zero-extend the low byte.
    Uxtb,
    /// Zero-extend the low halfword.
    Uxth,
    /// Zero-extend the low word.
    Uxtw,
    /// No extension.
    Uxtx,
    /// Sign-extend the low byte.
    Sxtb,
    /// Sign-extend the low halfword.
    Sxth,
    /// Sign-extend the low word.
    Sxtw,
    /// No extension.
    Sxtx,
}

/// An exception the guest raises with an instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExceptionKind {
    /// `SVC #imm`: a supervisor call, the guest's request to the host.
    SupervisorCall,
    /// `BRK #imm`: a breakpoint.
    Breakpoint,
    /// `HLT #imm`: a halt.
    Halt,
    /// `UDF #imm`: the permanently-undefined encoding.
    ///
    /// A real instruction that traps rather than a malformed word: it is what a
    /// compiler leaves where code must never be entered, and what a linker's
    /// alignment padding decodes as. Surfacing it keeps a body that contains one
    /// translatable - the trap belongs to execution, not to lowering.
    Undefined,
}

/// Which barrier a `DMB`/`DSB`/`ISB` word names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarrierKind {
    /// `DMB`: order memory accesses before it against those after it.
    Dmb,
    /// `DSB`: the same, and wait for completion.
    Dsb,
    /// `ISB`: discard fetched instructions.
    Isb,
}

/// Which bitfield operation an `SBFM`/`BFM`/`UBFM` word encodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitfieldOperation {
    /// `SBFM`: sign-extend the field into the destination.
    Signed,
    /// `BFM`: insert the field into the destination's low bits.
    Insert,
    /// `UBFM`: zero-extend the field into the destination.
    Unsigned,
}

/// The guest's cache line, in bytes.
///
/// One number, used three ways: `CTR_EL0` reports it as `DminLine`,
/// `DCZID_EL0` reports it as the `DC ZVA` block size, and the lowering of
/// `DC ZVA` zeroes exactly this many bytes. Those agreeing by construction is
/// the point - a guest that reads the line size and then zeroes a line must get
/// the same answer from both.
pub const CACHE_LINE_BYTES: usize = 64;

/// System registers the reference subset models with a defined value.
///
/// Each register listed here is read-only in the architecture or
/// software-defined, so a constant is a faithful model of what a guest can
/// observe while no operating system writes the register. The `libc.so.6`
/// census also contains `MRS` reads of `S3_3_C2_C5_1` and `S3_3_C10_C2_4`.
/// Neither has a value the architecture pins down for a guest: the
/// disassembler names them only by their encoding, not as readable system
/// registers. Both stay unsupported instead of being modelled with a guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemRegister {
    /// `TPIDR_EL0` (`S3_3_C13_C0_2`): thread pointer, software-defined.
    ThreadPointerEl0,
    /// `TPIDR2_EL0` (`S3_3_C13_C0_5`): second thread pointer, software-defined.
    ThreadPointer2El0,
    /// `CTR_EL0` (`S3_3_C0_C0_1`): cache type register.
    CacheTypeEl0,
    /// `DCZID_EL0` (`S3_3_C0_C0_7`): data cache zero ID register.
    DataCacheZeroIdEl0,
    /// `FPCR` (`S3_3_C4_C4_0`): floating-point control register.
    FloatingPointControl,
    /// `FPSR` (`S3_3_C4_C4_1`): floating-point status register.
    FloatingPointStatus,
}

impl SystemRegister {
    /// The value this register reads as.
    ///
    /// The thread pointers are software-defined and nothing in the subset
    /// writes them, so they read as zero. `CTR_EL0` reports the line size in
    /// [`CACHE_LINE_BYTES`] with PIPT instruction caching, which is what
    /// cache-sizing code in the guest expects. `DCZID_EL0` clears `DZ`, so the
    /// guest is told `DC ZVA` is allowed, and reports the same block size - the
    /// two must agree, because a guest reads one and executes the other. The
    /// floating-point registers read as zero because no floating-point
    /// instruction is in the subset.
    pub const fn value(self) -> u64 {
        match self {
            Self::ThreadPointerEl0 | Self::ThreadPointer2El0 => 0,
            Self::CacheTypeEl0 => 0x8444_c004,
            // DZ clear, and BS = log2 of the block size in words.
            Self::DataCacheZeroIdEl0 => ((CACHE_LINE_BYTES / 4) as u64).trailing_zeros() as u64,
            Self::FloatingPointControl | Self::FloatingPointStatus => 0,
        }
    }
}

/// Map the four-bit condition field to a [`Condition`]. Codes 1110 and 1111
/// are the AL/NV pair; `B.cond` treats 1111 as always taken, while the
/// conditional-select encodings leave both undefined.
/// The value an `fmov` immediate's eight bits expand to, as raw bits.
///
/// The encoding is the architecture's: one sign bit, a two-bit exponent prefix
/// whose upper bit is replicated, and a four-bit fraction that the rest of the
/// mantissa follows with zeros. `double` selects the width the expansion lands
/// in, which is the whole of the difference between the `S` and `D` rows.
#[must_use]
pub fn fmov_immediate(imm8: u8, double: bool) -> u64 {
    let sign = u64::from(imm8 >> 7);
    let bit6 = u64::from((imm8 >> 6) & 1);
    let bit5 = u64::from((imm8 >> 5) & 1);
    let bit4 = u64::from((imm8 >> 4) & 1);
    let fraction = u64::from(imm8 & 0xf);
    if double {
        let exponent = ((1 - bit6) << 10) | (bit6 * 0x3fc) | (bit5 << 1) | bit4;
        (sign << 63) | (exponent << 52) | (fraction << 48)
    } else {
        // The prefix bit is replicated over the exponent's width, which is
        // eight bits at 9..2 for a double and five at 6..2 for a single. The
        // single row used four bits here and answered a sixteenth of the value.
        let exponent = ((1 - bit6) << 7) | (bit6 * 0x7c) | (bit5 << 1) | bit4;
        (sign << 31) | (exponent << 23) | (fraction << 19)
    }
}

fn condition_code(bits: u32) -> Option<Condition> {
    Some(match bits {
        0 => Condition::Eq,
        1 => Condition::Ne,
        2 => Condition::Cs,
        3 => Condition::Cc,
        4 => Condition::Mi,
        5 => Condition::Pl,
        6 => Condition::Vs,
        7 => Condition::Vc,
        8 => Condition::Hi,
        9 => Condition::Ls,
        10 => Condition::Ge,
        11 => Condition::Lt,
        12 => Condition::Gt,
        13 => Condition::Le,
        _ => return None,
    })
}

/// What one row of the register-offset load/store class means.
///
/// This class encodes its operation per row, not per bit: opc is not a load
/// flag. Naming the rows in one table keeps the decoder from re-deriving the
/// meaning of a field in each branch, which is how a store quietly becomes a
/// signed load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegisterOffsetKind {
    /// Store Rt at the computed address.
    Store,
    /// Load and zero-extend to 64 bits.
    Load,
    /// Load and sign-extend from the access width to 64 bits.
    LoadSigned,
}

impl RegisterOffsetKind {
    const fn loads(self) -> bool {
        !matches!(self, Self::Store)
    }

    const fn is_signed(self) -> bool {
        matches!(self, Self::LoadSigned)
    }
}

/// The register-offset class as a grid of size (bits 31:30) by opc (bits
/// 23:22). size 0, 1 and 2 are the byte, halfword and word rows; size 3 is
/// the doubleword row, where opc 2 is PRFM. opc 3 is the 32-bit-result
/// signed load on the byte and halfword rows and unallocated elsewhere.
/// None is the explicit "not modelled" answer, which the decoder turns into
/// UnsupportedInstruction.
const REGISTER_OFFSET_ROWS: [[Option<RegisterOffsetKind>; 4]; 4] = [
    // size 0: STRB, LDRB, LDRSB (32-bit), LDRSB (64-bit).
    [
        Some(RegisterOffsetKind::Store),
        Some(RegisterOffsetKind::Load),
        Some(RegisterOffsetKind::LoadSigned),
        Some(RegisterOffsetKind::LoadSigned),
    ],
    // size 1: STRH, LDRH, LDRSH (32-bit), LDRSH (64-bit).
    [
        Some(RegisterOffsetKind::Store),
        Some(RegisterOffsetKind::Load),
        Some(RegisterOffsetKind::LoadSigned),
        Some(RegisterOffsetKind::LoadSigned),
    ],
    // size 2: STR, LDR, LDRSW, and opc 3, which the architecture leaves
    // unallocated here.
    [
        Some(RegisterOffsetKind::Store),
        Some(RegisterOffsetKind::Load),
        Some(RegisterOffsetKind::LoadSigned),
        None,
    ],
    // size 3: STR, LDR, and opc 2 and 3, which are PRFM - not a load.
    [
        Some(RegisterOffsetKind::Store),
        Some(RegisterOffsetKind::Load),
        None,
        None,
    ],
];

fn register_offset_kind(size: u32, opc: u32) -> Option<RegisterOffsetKind> {
    REGISTER_OFFSET_ROWS[size as usize][opc as usize]
}

/// The operation a logical shifted-register row names, shared by the 64-bit
/// and the 32-bit forms so the opc mapping lives in one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LogicalOp {
    And,
    Orr,
    Eor,
    /// `ANDS`, the flag-setting row: `TST` and the `BICS` twin live here too.
    Ands,
}

const LOGICAL_OP_ROWS: [Option<LogicalOp>; 4] = [
    Some(LogicalOp::And),
    Some(LogicalOp::Orr),
    Some(LogicalOp::Eor),
    Some(LogicalOp::Ands),
];

/// Decode one 32-bit A64 instruction word.
///
/// `offset` is the byte offset of the instruction inside the function, used
/// only for error reporting.
pub fn decode(word: u32, offset: usize) -> Result<Arm64Instruction, TranslationError> {
    let sf = word >> 31;
    let rd = (word & 0x1f) as u8;
    let rn = ((word >> 5) & 0x1f) as u8;
    let rm = ((word >> 16) & 0x1f) as u8;

    // UDF: bits [31:16] are zero, which is the permanently-undefined space and
    // nothing else. Decoded first, because it is a real instruction that traps:
    // a body whose extent carries alignment padding ends in these words, and
    // refusing the word refused the whole function - `__set_thread_area` in a
    // musl static binary is twelve bytes of code in a sixteen-byte range.
    if word >> 16 == 0 {
        return Ok(Arm64Instruction::Exception {
            kind: ExceptionKind::Undefined,
            immediate: (word & 0xffff) as u16,
        });
    }

    // SVC, BRK and HLT: an exception the guest raises. Decoded so the engine
    // can surface it rather than refuse the instruction; the immediate is the
    // only operand the encoding carries.
    if word & 0xffe0_001f == 0xd400_0001 {
        return Ok(Arm64Instruction::Exception {
            kind: ExceptionKind::SupervisorCall,
            immediate: ((word >> 5) & 0xffff) as u16,
        });
    }
    if word & 0xffe0_001f == 0xd420_0000 {
        return Ok(Arm64Instruction::Exception {
            kind: ExceptionKind::Breakpoint,
            immediate: ((word >> 5) & 0xffff) as u16,
        });
    }
    if word & 0xffe0_001f == 0xd440_0000 {
        return Ok(Arm64Instruction::Exception {
            kind: ExceptionKind::Halt,
            immediate: ((word >> 5) & 0xffff) as u16,
        });
    }

    // BR and BLR: branch to an address the instruction does not carry. Both are
    // decoded so the interpreter can execute them and so a refusal can name the
    // mnemonic and the register; neither is lowered.
    if word & 0xffff_fc1f == 0xd61f_0000 {
        return Ok(Arm64Instruction::BranchRegister { rn });
    }
    if word & 0xffff_fc1f == 0xd63f_0000 {
        return Ok(Arm64Instruction::BranchLinkRegister { rn });
    }

    // B and BL (signed imm26, relative to the instruction address).
    if word & 0xfc00_0000 == 0x1400_0000 || word & 0xfc00_0000 == 0x9400_0000 {
        let immediate = sign_extend(u64::from(word & 0x03ff_ffff), 26) << 2;
        if word & 0xfc00_0000 == 0x9400_0000 {
            return Ok(Arm64Instruction::BranchLink {
                displacement: immediate,
            });
        }
        return Ok(Arm64Instruction::Branch {
            displacement: immediate,
        });
    }

    // Barriers: `DMB`, `DSB` and `ISB`, which differ in the low byte and share
    // the option field above it.
    if word & 0xffff_f0ff == 0xd503_30bf {
        return Ok(Arm64Instruction::Barrier {
            kind: BarrierKind::Dmb,
        });
    }
    if word & 0xffff_f0ff == 0xd503_309f {
        return Ok(Arm64Instruction::Barrier {
            kind: BarrierKind::Dsb,
        });
    }
    if word & 0xffff_f0ff == 0xd503_30df {
        return Ok(Arm64Instruction::Barrier {
            kind: BarrierKind::Isb,
        });
    }

    // HINT space: NOP, YIELD, WFE/WFI/SEV, BTI and the pointer-authentication
    // hints, encoded as `1101 0101 0000 0011 0010 CRm op2 11111`.
    //
    // All of them retire. The architecture says so for the ones whose feature
    // may be absent - `bti`, `paciasp`, `autiasp` and `xpaclri` execute as NOPs
    // when the feature is not implemented, which is the state this engine
    // models - and the fixture `hints` pins that reading on both backends.
    if word & 0xffff_f01f == 0xd503_201f {
        return Ok(Arm64Instruction::Hint {
            immediate: ((word >> 5) & 0x7f) as u8,
        });
    }

    // B.cond.
    if word & 0xff00_0010 == 0x5400_0000 {
        let condition = condition_code(word & 0xf).unwrap_or(Condition::Al);
        let immediate = sign_extend(u64::from((word >> 5) & 0x7ffff), 19) << 2;
        return Ok(Arm64Instruction::BranchCondition {
            condition,
            displacement: immediate,
        });
    }

    // CBZ / CBNZ Xn, signed imm19.
    if word & 0x7e00_0000 == 0x3400_0000 {
        let rt = rd;
        check_gpr_or_zero(rt, offset)?;
        let nonzero = (word >> 24) & 1 != 0;
        let displacement = sign_extend(u64::from((word >> 5) & 0x7ffff), 19) << 2;
        if sf == 1 {
            return Ok(Arm64Instruction::CompareBranch {
                rt,
                nonzero,
                displacement,
            });
        }
        return Ok(Arm64Instruction::CompareBranch32 {
            rt,
            nonzero,
            displacement,
        });
    }

    // TBZ / TBNZ Xt, #bit, signed imm14. Bit 31 is the high bit of the bit
    // position and bits 23..19 hold its low five bits.
    if word & 0x7e00_0000 == 0x3600_0000 {
        let rt = rd;
        check_gpr_or_zero(rt, offset)?;
        let bit = (((word >> 31) & 1) as u8) << 5 | (((word >> 19) & 0x1f) as u8);
        return Ok(Arm64Instruction::TestBitBranch {
            rt,
            bit,
            nonzero: (word >> 24) & 1 != 0,
            displacement: sign_extend(u64::from((word >> 5) & 0x3fff), 14) << 2,
        });
    }

    // RET X30 is the subroutine return the executor knows: BL updates X30 and a RET
    // to the in-function link address ends the body.
    if word & 0xffff_fc1f == 0xd65f_0000 {
        if rn == 30 {
            return Ok(Arm64Instruction::Return);
        }
        // `RET Xn` with any other register is `BR Xn` in the architecture: the
        // register is read and the PC is set to it. It decodes as the indirect branch
        // rather than being refused, because refusing it was a gap in this decoder and
        // not a fact about the instruction - `busybox stat /` reaches one at code
        // offset 4 of the body it enters, which is what stopped the reference
        // interpreter from running the image at all. It is not a `Return`: a body that
        // leaves through it has not gone back to its caller, it has branched somewhere
        // the code map may or may not hold.
        return Ok(Arm64Instruction::BranchRegister { rn });
    }

    let op = (word >> 30) & 1;
    let set_flags = (word >> 29) & 1;
    let arithmetic_group = (word >> 24) & 0x1f;
    let shift_bits = (word >> 22) & 0x3;
    let bit_21 = (word >> 21) & 1;
    let imm6 = (word >> 10) & 0x3f;

    // CMP Xn, Xm is SUBS XZR, Xn, Xm (shifted-register form).
    if sf == 1
        && op == 1
        && set_flags == 1
        && arithmetic_group == 0b0_1011
        && shift_bits == 0
        && bit_21 == 0
        && imm6 == 0
        && rd == 31
    {
        // `S` is set here, so a field of 31 is the zero register in both
        // operand positions: `cmp xzr, x3` is a compare against zero, and the
        // shifted forms land in the `Subs` arm below.
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        return Ok(Arm64Instruction::CompareRegister { rn, rm });
    }

    // ADD/SUB (extended register): the same arithmetic group with bit 21 set.
    // The second operand is widened from a narrower width and then shifted, and
    // the form exists at both widths with and without flags. With `S` set a
    // field of 31 is the zero register in all three positions, which is what
    // makes `subs xzr, x2, w0, sxtw` a compare; with `S` clear the 64-bit form
    // reads and writes the stack pointer through `Rn` and `Rd`.
    if arithmetic_group == 0b0_1011 && (word >> 22) & 0b11 == 0 && bit_21 == 1 {
        let option = ((word >> 13) & 0b111) as u8;
        let amount = ((word >> 10) & 0b111) as u8;
        if amount > 4 {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        let extend = match option {
            0 => Extend::Uxtb,
            1 => Extend::Uxth,
            2 => Extend::Uxtw,
            3 => Extend::Uxtx,
            4 => Extend::Sxtb,
            5 => Extend::Sxth,
            6 => Extend::Sxtw,
            _ => Extend::Sxtx,
        };
        let wide = sf == 1;
        if set_flags == 1 {
            check_gpr_or_zero(rd, offset)?;
            check_gpr_or_zero(rn, offset)?;
            check_gpr_or_zero(rm, offset)?;
        } else if wide {
            check_gpr_or_sp(rd, offset)?;
            check_gpr_or_sp(rn, offset)?;
            // "Add/subtract (extended register)" allows SP in Rn and Rd, but
            // Rm is a register: 31 there is the zero register.
            check_gpr_or_zero(rm, offset)?;
        } else {
            // The 32-bit form reads `WSP` from `Rn` and writes `WZR` to `Rd`.
            check_gpr_or_zero(rd, offset)?;
            check_gpr_or_sp(rn, offset)?;
            check_gpr_or_zero(rm, offset)?;
        }
        return Ok(Arm64Instruction::ExtendedArithmetic {
            rd,
            rn,
            rm,
            option: extend,
            amount,
            subtract: op == 1,
            set_flags: set_flags == 1,
            wide,
        });
    }

    // ADD/SUB (shifted register), including the documented LSL/LSR/ASR
    // operand shifts. Flag-setting variants are only accepted for CMP.
    if sf == 1 && set_flags == 0 && arithmetic_group == 0b0_1011 && shift_bits <= 2 && bit_21 == 0 {
        // A field of 31 is the zero register in all three positions here.
        // ARM Architecture Reference Manual, "SUB (shifted register)" and its
        // alias "NEG <Xd>, <Xm>" = "SUB <Xd>, XZR, <Xm>": this form may not name
        // the stack pointer as an operand or a destination, and register 31 is
        // ZR in every position. "ADD (extended register)" is where SP lives.
        // The stack pointer has no encoding in the shifted-register variant at all;
        // `add sp, sp, x0` is the extended variant with option UXTX (0x8b2063ff,
        // bit 21 set), and it decodes in its own arm. Reading 31 as the stack
        // pointer in this form turned every `neg xd, xm` - `sub xd, xzr, xm` -
        // into `sp - xm`, which is what walked memrchr_aligned backwards through
        // the stack.
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        let shift = decode_shift(shift_bits);
        return Ok(if op == 0 && shift == Shift::Lsl && imm6 == 0 {
            Arm64Instruction::Add { rd, rn, rm }
        } else if op == 1 && shift == Shift::Lsl && imm6 == 0 {
            Arm64Instruction::Sub { rd, rn, rm }
        } else if op == 0 {
            Arm64Instruction::AddShifted {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
            }
        } else {
            Arm64Instruction::SubShifted {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
            }
        });
    }

    // Flag-setting ADD/SUB (shifted register) with a real destination. The
    // XZR-destination CMP form is decoded above; CMN and shifted CMP stay
    // unsupported rather than being guessed at.
    if sf == 1 && set_flags == 1 && arithmetic_group == 0b0_1011 && shift_bits <= 2 && bit_21 == 0 {
        // With `S` set, a field of 31 is the zero register in all three
        // positions: `subs xzr, xzr, x3, lsr #32` is a compare whose first
        // operand is zero, and `cmn`/shifted `cmp` land here too.
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        let shift = decode_shift(shift_bits);
        return Ok(if op == 0 {
            Arm64Instruction::Adds {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
            }
        } else {
            Arm64Instruction::Subs {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
            }
        });
    }

    let opc = (word >> 29) & 0x3;
    // MADD/MSUB, both widths, with `Ra` 31 as the zero register for the
    // `mul` and `mneg` aliases. The rest of the 3-source group (the widening
    // multiplies and the signed high multiply) stays unsupported.
    let op54 = (word >> 29) & 0x3;
    let multiply_group = (word >> 24) & 0x1f;
    let op31 = (word >> 21) & 0x7;
    let multiply_subtract = (word >> 15) & 1;
    let ra = ((word >> 10) & 0x1f) as u8;
    if op54 == 0 && multiply_group == 0b1_1011 && op31 == 0 {
        // A field of 31 is the zero register in all three positions here:
        // "Data-processing (3 source)" has no stack-pointer form.
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        if ra != 31 {
            check_gpr(ra, offset)?;
        }
        return Ok(match (sf, multiply_subtract) {
            (1, 0) => Arm64Instruction::MultiplyAdd { rd, rn, rm, ra },
            (1, _) => Arm64Instruction::MultiplySub { rd, rn, rm, ra },
            (0, 0) => Arm64Instruction::MultiplyAdd32 { rd, rn, rm, ra },
            _ => Arm64Instruction::MultiplySub32 { rd, rn, rm, ra },
        });
    }

    // UMULH Xd, Xn, Xm: the high half of the unsigned 128-bit product. The
    // signed form and the 32-bit encodings do not share this shape and stay
    // unsupported.
    if sf == 1
        && op54 == 0
        && multiply_group == 0b1_1011
        && op31 == 0b110
        && multiply_subtract == 0
        && ra == 31
    {
        // `UMULH` is the same row of the table: 31 is the zero register in all
        // three positions.
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        return Ok(Arm64Instruction::MultiplyHighUnsigned { rd, rn, rm });
    }

    // SMULH Xd, Xn, Xm: the signed sibling, the same row of the table with
    // `op31` 0b010. It was left out with the widening multiplies, and the
    // difference from UMULH is the sign of the multiply and nothing else - which
    // is why a decoder that ignored `op31` would answer the unsigned product for
    // a negative pair and every case with two positive operands would pass.
    if sf == 1
        && op54 == 0
        && multiply_group == 0b1_1011
        && op31 == 0b010
        && multiply_subtract == 0
        && ra == 31
    {
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        return Ok(Arm64Instruction::MultiplyHighSigned { rd, rn, rm });
    }

    let logical_group = (word >> 24) & 0x1f;
    // Data-processing (2 source), the variable shifts: `sf 0 0 11010110 Rm
    // opcode Rn Rd`, with opcode 8..11 naming LSL, LSR, ASR and ROR. Both
    // widths decode; the shift count is the register's low bits, mod 32 or 64.
    // The mask covers bits 30 and 29 as well as 28:21. Without them the
    // one-source group above matches here - its `opcode` field sits where the
    // divide opcode does - and `rev x1, x0` (opcode 000011 at 64 bits) decodes
    // as `sdiv x1, x0, x0`. Bits 30 and 29 are zero in every two-source
    // encoding, so pinning them costs nothing.
    if word & 0x7fe0_0000 == 0x1ac0_0000 {
        let opcode = (word >> 10) & 0x3f;
        let op = match opcode {
            0b001000 => Some(Shift::Lsl),
            0b001001 => Some(Shift::Lsr),
            0b001010 => Some(Shift::Asr),
            0b001011 => Some(Shift::Ror),
            _ => None,
        };
        if let Some(op) = op {
            // "Data-processing (2 source)": 31 is the zero register in Rd, Rn
            // and Rm. A shift count read from the zero register is zero, and a
            // value read from it is zero.
            check_gpr_or_zero(rd, offset)?;
            check_gpr_or_zero(rn, offset)?;
            check_gpr_or_zero(rm, offset)?;
            return Ok(Arm64Instruction::VariableShift {
                rd,
                rn,
                rm,
                op,
                wide: sf == 1,
            });
        }
        // Opcodes 2 and 3 with `S` clear are the divides. The same opcodes with
        // `S` set belong to a different row of the table (the carry forms), and
        // the mask above ignores `S`, so the bit is read here rather than
        // assumed.
        if (word >> 29) & 1 == 0 && (opcode == 0b000010 || opcode == 0b000011) {
            // Same group, same rule: 31 is the zero register in all three
            // positions. `udiv x1, xzr, x2` is zero divided by x2.
            check_gpr_or_zero(rd, offset)?;
            check_gpr_or_zero(rn, offset)?;
            check_gpr_or_zero(rm, offset)?;
            return Ok(Arm64Instruction::Divide {
                rd,
                rn,
                rm,
                signed: opcode == 0b000011,
                wide: sf == 1,
            });
        }
    }

    // Logical (immediate), both widths: AND/ORR/EOR against one expanded
    // bitmask. ANDS (opc 3) stays unsupported, as its shifted form already is,
    // and a reserved mask field falls through to the unsupported tail.
    if word & 0x1f80_0000 == 0x1200_0000 && (sf == 1 || (word >> 22) & 1 == 0) {
        let datasize = if sf == 1 { 64 } else { 32 };
        let n = (word >> 22) & 1;
        let immr = (word >> 16) & 0x3f;
        let imms = (word >> 10) & 0x3f;
        if let Some(immediate) = decode_logical_immediate(n, immr, imms, datasize) {
            // Register 31 is SP in the 64-bit AND/ORR/EOR immediate forms and
            // XZR in the 32-bit ones, which is the difference between this form
            // and its register form: `and sp, x1, #0xf` is how a real `_start`
            // aligns the stack at entry, while `and w0, w1, #0xf` with 31 means
            // the zero register. ANDS (opc 3) never reaches here.
            if opc == 3 {
                check_gpr_or_zero(rd, offset)?;
                check_gpr_or_zero(rn, offset)?;
            } else if sf == 1 {
                check_gpr_or_sp(rd, offset)?;
                check_gpr_or_sp(rn, offset)?;
            } else {
                check_gpr_or_zero(rd, offset)?;
                check_gpr_or_zero(rn, offset)?;
            }
            return Ok(match (sf, opc) {
                (1, 0) => Arm64Instruction::AndImmediate { rd, rn, immediate },
                (1, 1) => Arm64Instruction::OrrImmediate { rd, rn, immediate },
                (1, 2) => Arm64Instruction::EorImmediate { rd, rn, immediate },
                (0, 0) => Arm64Instruction::AndImmediate32 {
                    rd,
                    rn,
                    immediate: immediate as u32,
                },
                (0, 1) => Arm64Instruction::OrrImmediate32 {
                    rd,
                    rn,
                    immediate: immediate as u32,
                },
                (0, 2) => Arm64Instruction::EorImmediate32 {
                    rd,
                    rn,
                    immediate: immediate as u32,
                },
                // ANDS against a bitmask: `tst` shares the encoding, and in
                // both widths a field of 31 is the zero register - ANDS never
                // writes SP, unlike the 64-bit AND/ORR/EOR immediates above.
                (1, 3) => Arm64Instruction::AndsImmediate {
                    rd,
                    rn,
                    immediate,
                    wide: true,
                },
                (0, 3) => Arm64Instruction::AndsImmediate {
                    rd,
                    rn,
                    immediate: u64::from(immediate as u32),
                    wide: false,
                },
                _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
            });
        }
    }

    // Logical (shifted-register), 64-bit, with LSL/LSR/ASR.
    if sf == 1 && logical_group == 0b0_1010 && shift_bits <= 2 {
        let shift = decode_shift(shift_bits);
        // ORR with the zero register as its first source is the `mov` alias,
        // and with both sources it clears the destination. Register 31 in this
        // form is the zero register and never the stack pointer, so neither
        // alias has to answer the stack-pointer question.
        if bit_21 == 0 && opc == 1 && rn == 31 && shift == Shift::Lsl && imm6 == 0 {
            if rm == 31 {
                // `mov xd, xzr`: a destination of 31 is the zero register, so
                // the move writes nothing.
                check_gpr_or_zero(rd, offset)?;
                return Ok(Arm64Instruction::MovZero { rd });
            }
            check_registers(&[rd, rm], offset)?;
            return Ok(Arm64Instruction::MovRegister { rd, rm });
        }
        // ANDS never writes SP: in this form a field of 31 is the zero register
        // in both widths, so the destination may be 31 and is discarded.
        if opc == 3 {
            check_gpr_or_zero(rd, offset)?;
            check_gpr_or_zero(rm, offset)?;
        } else {
            // The logical shifted-register group is the same rule as its
            // flag-setting branch above: 31 is the zero register in Rd and Rm.
            // This is the arm that refused 0xaa1f2138, `orr x24, x9, xzr,
            // lsl #8`, on the run.
            check_gpr_or_zero(rd, offset)?;
            check_gpr_or_zero(rm, offset)?;
        }
        check_gpr_or_zero(rn, offset)?;
        return match LOGICAL_OP_ROWS[opc as usize] {
            Some(LogicalOp::Ands) => Ok(Arm64Instruction::AndsShifted {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
                invert: bit_21 == 1,
                wide: true,
            }),
            Some(LogicalOp::And) => Ok(Arm64Instruction::And {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
                invert: bit_21 == 1,
            }),
            Some(LogicalOp::Orr) => Ok(Arm64Instruction::Orr {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
                invert: bit_21 == 1,
            }),
            Some(LogicalOp::Eor) => Ok(Arm64Instruction::Eor {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
                invert: bit_21 == 1,
            }),
            _ => Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
    }

    // ADD/SUB (shifted register), 32-bit. Register 31 is WZR here, not SP.
    if sf == 0
        && set_flags == 0
        && arithmetic_group == 0b0_1011
        && shift_bits <= 2
        && bit_21 == 0
        && imm6 < 32
    {
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        let shift = decode_shift(shift_bits);
        return Ok(if op == 0 {
            Arm64Instruction::AddShifted32 {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
            }
        } else {
            Arm64Instruction::SubShifted32 {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
            }
        });
    }

    // ADDS/SUBS (shifted register), 32-bit, with a real destination. The
    // WZR-destination form is the compare decoded below; without this arm a
    // 32-bit SUBS that writes a register matches neither the ADD/SUB arm above
    // (which requires `S` clear) nor the compare arm (which requires `Rd` 31),
    // and falls out as unsupported.
    if sf == 0
        && set_flags == 1
        && arithmetic_group == 0b0_1011
        && shift_bits <= 2
        && bit_21 == 0
        && rd != 31
        && imm6 < 32
    {
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        let shift = decode_shift(shift_bits);
        return Ok(if op == 0 {
            Arm64Instruction::Adds32 {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
            }
        } else {
            Arm64Instruction::Subs32 {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
            }
        });
    }

    // CMP Wn, Wm{, shift #amount}: SUBS WZR, Wn, Wm.
    if sf == 0
        && op == 1
        && set_flags == 1
        && arithmetic_group == 0b0_1011
        && shift_bits <= 2
        && bit_21 == 0
        && rd == 31
        && imm6 < 32
    {
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        return Ok(Arm64Instruction::CompareRegister32 {
            rn,
            rm,
            shift: decode_shift(shift_bits),
            amount: imm6 as u8,
        });
    }

    // Logical (shifted-register), 32-bit, with LSL/LSR/ASR.
    if sf == 0 && logical_group == 0b0_1010 && shift_bits <= 2 && imm6 < 32 {
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rm, offset)?;
        let shift = decode_shift(shift_bits);
        if bit_21 == 0 && opc == 1 && rn == 31 && shift == Shift::Lsl && imm6 == 0 {
            return Ok(Arm64Instruction::MovRegister32 { rd, rm });
        }
        check_gpr_or_zero(rn, offset)?;
        return match LOGICAL_OP_ROWS[opc as usize] {
            Some(LogicalOp::Ands) => Ok(Arm64Instruction::AndsShifted {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
                invert: bit_21 == 1,
                wide: false,
            }),
            Some(LogicalOp::And) => Ok(Arm64Instruction::And32 {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
                invert: bit_21 == 1,
            }),
            Some(LogicalOp::Orr) => Ok(Arm64Instruction::Orr32 {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
                invert: bit_21 == 1,
            }),
            Some(LogicalOp::Eor) => Ok(Arm64Instruction::Eor32 {
                rd,
                rn,
                rm,
                shift,
                amount: imm6 as u8,
                invert: bit_21 == 1,
            }),
            _ => Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
    }

    // MOVN / MOVZ / MOVK Xd, #imm16, LSL #shift.
    let move_group = (word >> 23) & 0x3f;
    let hw = (word >> 21) & 0x3;
    // sf = 1 is the 64-bit form; sf = 0 is the 32-bit form, whose result is
    // zero-extended into the 64-bit destination register.
    if (opc == 0b00 || opc == 0b10 || opc == 0b11) && move_group == 0b100101 && (sf == 1 || hw < 2)
    {
        // MOVN/MOVZ/MOVK: 31 in Rd is the zero register, so the result is
        // discarded.
        check_gpr_or_zero(rd, offset)?;
        let shift = (hw * 16) as u8;
        let immediate = u64::from((word >> 5) & 0xffff);
        let shifted = immediate << shift;
        // MOVN writes the inverted field, which the plain immediate moves
        // already represent: the architectural effect is one register write.
        let inverted = !shifted;
        return Ok(match (sf, opc) {
            (1, 0b00) => Arm64Instruction::MovImmediate {
                rd,
                immediate: inverted,
            },
            (1, 0b10) => Arm64Instruction::MovImmediate {
                rd,
                immediate: shifted,
            },
            (1, _) => Arm64Instruction::MovKeep {
                rd,
                immediate,
                shift,
            },
            (0, 0b00) => Arm64Instruction::MovImmediate32 {
                rd,
                immediate: inverted & 0xffff_ffff,
            },
            (_, 0b10) => Arm64Instruction::MovImmediate32 {
                rd,
                immediate: shifted & 0xffff_ffff,
            },
            _ => Arm64Instruction::MovKeep32 {
                rd,
                immediate,
                shift,
            },
        });
    }

    // ADD/SUB (immediate), including SP adjustments used by stack frames.
    if sf == 1 && word & 0x1f00_0000 == 0x1100_0000 && set_flags == 0 {
        check_gpr_or_sp(rd, offset)?;
        check_gpr_or_sp(rn, offset)?;
        let immediate =
            u64::from((word >> 10) & 0xfff) << (if (word >> 22) & 1 == 0 { 0 } else { 12 });
        return Ok(if op == 0 {
            Arm64Instruction::AddImmediate { rd, rn, immediate }
        } else {
            Arm64Instruction::SubImmediate { rd, rn, immediate }
        });
    }

    // CMP Xn, #imm12{, LSL #12}: SUBS XZR, Xn, #imm, and the ADDS XZR form
    // compilers also emit. The two set the carry flag differently, so the
    // operation travels with the instruction.
    if sf == 1 && word & 0x1f00_0000 == 0x1100_0000 && set_flags == 1 && rd == 31 {
        // "Add/subtract (immediate)" allows the stack pointer in Rn, so 31
        // here is SP and not the zero register: `cmp sp, #0` is a real
        // encoding and compares against the stack pointer.
        check_gpr_or_sp(rn, offset)?;
        let immediate =
            u64::from((word >> 10) & 0xfff) << (if (word >> 22) & 1 == 0 { 0 } else { 12 });
        let operation = if op == 0 {
            CompareOperation::Add
        } else {
            CompareOperation::Subtract
        };
        return Ok(Arm64Instruction::CompareImmediate {
            rn,
            immediate,
            operation,
        });
    }

    // ADDS/SUBS Xd, Xn, #imm{, LSL #12} with a real destination register.
    // Register 31 in either place is the SP or XZR encoding, which stays
    // unsupported here rather than being guessed at.
    if sf == 1 && word & 0x1f00_0000 == 0x1100_0000 && set_flags == 1 && rd != 31 && rn != 31 {
        let immediate =
            u64::from((word >> 10) & 0xfff) << (if (word >> 22) & 1 == 0 { 0 } else { 12 });
        return Ok(if op == 0 {
            Arm64Instruction::AddsImmediate { rd, rn, immediate }
        } else {
            Arm64Instruction::SubsImmediate { rd, rn, immediate }
        });
    }

    // 32-bit ADD/SUB (immediate). Register 31 is WZR here, not SP.
    if sf == 0 && word & 0x1f00_0000 == 0x1100_0000 && set_flags == 0 {
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        let immediate =
            u64::from((word >> 10) & 0xfff) << (if (word >> 22) & 1 == 0 { 0 } else { 12 });
        return Ok(if op == 0 {
            Arm64Instruction::AddImmediate32 { rd, rn, immediate }
        } else {
            Arm64Instruction::SubImmediate32 { rd, rn, immediate }
        });
    }

    // CMP Wn, #imm12{, LSL #12}: SUBS WZR, Wn, #imm, and the ADDS WZR form.
    if sf == 0 && word & 0x1f00_0000 == 0x1100_0000 && set_flags == 1 && rd == 31 {
        // "Add/subtract (immediate)" allows the stack pointer in Rn, so 31
        // here is SP and not the zero register: `cmp sp, #0` is a real
        // encoding and compares against the stack pointer.
        check_gpr_or_sp(rn, offset)?;
        let immediate =
            u64::from((word >> 10) & 0xfff) << (if (word >> 22) & 1 == 0 { 0 } else { 12 });
        let operation = if op == 0 {
            CompareOperation::Add
        } else {
            CompareOperation::Subtract
        };
        return Ok(Arm64Instruction::CompareImmediate32 {
            rn,
            immediate,
            operation,
        });
    }

    // ADDS/SUBS Wd, Wn, #imm12{, LSL #12}: the flag-setting 32-bit immediate
    // forms with a real destination. Register 31 is WZR here, and the
    // XZR-destination CMP form is decoded above.
    if sf == 0 && word & 0x1f00_0000 == 0x1100_0000 && set_flags == 1 && rd != 31 {
        check_gpr(rd, offset)?;
        // Rn of the 32-bit add/sub immediate form is WSP when it reads 31.
        check_gpr_or_sp(rn, offset)?;
        let immediate =
            u64::from((word >> 10) & 0xfff) << (if (word >> 22) & 1 == 0 { 0 } else { 12 });
        return Ok(if op == 0 {
            Arm64Instruction::AddsImmediate32 { rd, rn, immediate }
        } else {
            Arm64Instruction::SubsImmediate32 { rd, rn, immediate }
        });
    }

    // EXTR, both widths: a funnel shift across the register pair, with `N`
    // matching the operand size and `lsb` inside it.
    if word & 0x7fa0_0000 == 0x1380_0000 && ((word >> 22) & 1) == sf {
        let lsb = ((word >> 10) & 0x3f) as u8;
        if sf == 1 {
            check_gpr_or_zero(rd, offset)?;
            check_gpr_or_zero(rn, offset)?;
            check_gpr_or_zero(rm, offset)?;
            return Ok(Arm64Instruction::Extract { rd, rn, rm, lsb });
        }
        if lsb < 32 {
            check_gpr_or_zero(rd, offset)?;
            check_gpr_or_zero(rn, offset)?;
            check_gpr_or_zero(rm, offset)?;
            return Ok(Arm64Instruction::Extract32 { rd, rn, rm, lsb });
        }
    }

    // LSR/LSL are UBFM aliases; ASR is an SBFM alias.
    let bitfield_opcode = word & 0x7f80_0000;
    if sf == 1 && matches!(bitfield_opcode, 0x5300_0000 | 0x1300_0000) && (word >> 22) & 1 == 1 {
        // The shift aliases of UBFM/SBFM: 31 is the zero register in both
        // positions, and the aliases take no stack pointer.
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        let immr = ((word >> 16) & 0x3f) as u8;
        let imms = ((word >> 10) & 0x3f) as u8;
        if opc == 0b10 {
            if imms == 63 {
                return Ok(Arm64Instruction::Lsr {
                    rd,
                    rn,
                    amount: immr,
                });
            }
            if immr == (imms.wrapping_add(1) & 0x3f) {
                let amount = 63 - imms;
                return Ok(Arm64Instruction::Lsl { rd, rn, amount });
            }
        } else if opc == 0 && imms == 63 {
            return Ok(Arm64Instruction::Asr {
                rd,
                rn,
                amount: immr,
            });
        }
    }

    // Load-acquire and store-release: the single-register forms at every width,
    // and the RCpc acquire loads. These are the plain load and store with an
    // ordering the guest cannot observe here, because a Barzek guest runs on
    // one thread and nothing else looks at the same memory. The ordering is
    // therefore decoded and dropped rather than left unmodelled: each word
    // lowers as the load or store of the same width and a zero offset.
    let ordering = word & 0x3fff_fc00;
    if ordering == 0x08df_fc00 || ordering == 0x38bf_c000 {
        let size = (word >> 30) & 0x3;
        // The acquire loads have all four sizes; the RCpc ones have no 64-bit
        // form, and the word that would be it is unallocated.
        if ordering == 0x38bf_c000 && size == 3 {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_sp(rn, offset)?;
        return Ok(Arm64Instruction::LoadSized {
            rt: rd,
            rn,
            offset: 0,
            width: 1u8 << size,
            signed: false,
        });
    }
    if ordering == 0x089f_fc00 {
        let size = (word >> 30) & 0x3;
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_sp(rn, offset)?;
        return Ok(Arm64Instruction::StoreSized {
            rt: rd,
            rn,
            offset: 0,
            width: 1u8 << size,
        });
    }

    // Unsigned-offset byte, halfword, and word LDR/STR.
    if word & 0x3f00_0000 == 0x3900_0000 {
        let size = (word >> 30) & 0x3;
        let opc = (word >> 22) & 0x3;
        // `opc` 00 stores, 01 loads zero-extended, 10 and 11 load and
        // sign-extend. The sign-extending loads are the byte and halfword ones
        // at every size, and the word one at size 2.
        if size < 3 || (size == 2 && opc >= 2) {
            if opc > 1 && size == 3 {
                return Err(TranslationError::UnsupportedInstruction { word, offset });
            }
            check_gpr_or_zero(rd, offset)?;
            check_gpr_or_sp(rn, offset)?;
            let width = 1u8 << size;
            let byte_offset = i64::from((word >> 10) & 0xfff) * i64::from(width);
            return Ok(if opc >= 1 {
                Arm64Instruction::LoadSized {
                    rt: rd,
                    rn,
                    offset: byte_offset,
                    width,
                    signed: opc >= 2,
                }
            } else {
                Arm64Instruction::StoreSized {
                    rt: rd,
                    rn,
                    offset: byte_offset,
                    width,
                }
            });
        }
    }

    // Unsigned-offset 64-bit LDR/STR.
    let memory_opcode = word & 0xffc0_0000;
    if memory_opcode == 0xf940_0000 || memory_opcode == 0xf900_0000 {
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_sp(rn, offset)?;
        let byte_offset = i64::from((word >> 10) & 0xfff) * 8;
        return Ok(if memory_opcode == 0xf940_0000 {
            Arm64Instruction::Load {
                rt: rd,
                rn,
                offset: byte_offset,
            }
        } else {
            Arm64Instruction::Store {
                rt: rd,
                rn,
                offset: byte_offset,
            }
        });
    }

    // Load/store register: the unscaled immediate family, which is every size
    // with an imm9 offset, in the plain, pre-index and post-index forms, and the
    // sign-extending loads. The signed variants are the ones a byte-at-a-time
    // string scan uses, so refusing them stops a real image at its first
    // character comparison.
    // The mask includes bit 26, the `V` bit: with it set the same fields are the
    // SIMD and FP load/store forms, which this engine does not model here, and
    // without it in the mask a `stur q20, [x5, #0xbc]` decoded as an integer
    // load, so a vector store was executed as a scalar read. Refusing the V=1
    // words is honest; running them as their integer neighbours is not.
    if word & 0x3f20_0000 == 0x3800_0000 {
        let size = (word >> 30) & 0x3;
        let opc = (word >> 22) & 0x3;
        // Size 3 with opc 2 or 3 is PRFM/PRFUM, a prefetch hint this engine has
        // no memory of and no need for. Refused by name rather than executed as
        // a load.
        if size == 0b11 && opc >= 0b10 {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        let mode = match (word >> 10) & 0x3 {
            0 => AddressMode::Offset,
            1 => AddressMode::PostIndex,
            3 => AddressMode::PreIndex,
            // 0b10 is the unprivileged LDTR/STTR family, which a user-mode guest
            // never needs; refused rather than silently run as its unscaled twin.
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_sp(rn, offset)?;
        return Ok(Arm64Instruction::LoadStoreIndexed {
            rt: rd,
            rn,
            offset: sign_extend(u64::from((word >> 12) & 0x1ff), 9),
            // opc 00 stores; 01 loads zero-extended; 10 and 11 load and
            // sign-extend.
            load: opc != 0,
            mode,
            width: 1 << size,
            signed: opc >= 0b10,
        });
    }

    // The multiply-add family: `sf op54 11011 op31 Rm o0 Ra Rn Rd`. `op31` is
    // 000 for `MADD`/`MSUB`, 001 for the signed long pair and 101 for the
    // unsigned one; 010 and 110 are the high multiplies, which are refused.
    let multiply = word & 0x7fe0_0000;
    if matches!(multiply, 0x1b20_0000 | 0x1ba0_0000) {
        let rm = ((word >> 16) & 0x1f) as u8;
        let ra = ((word >> 10) & 0x1f) as u8;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rd = (word & 0x1f) as u8;
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        check_gpr_or_zero(ra, offset)?;
        let subtract = (word >> 15) & 1 == 1;
        let signed = multiply == 0x1b20_0000;
        return Ok(Arm64Instruction::MultiplyLong {
            rd,
            rn,
            rm,
            ra,
            subtract,
            signed,
        });
    }

    // The exclusive load and store: `sz 001000 o2 L o1 Rs o0 Rt`. One thread
    // cannot contend, so the acquire and release spellings (`LDAXR`, `STLXR`)
    // mean exactly what the plain ones mean here; what is modelled is the
    // monitor. `o2` and `o0` are fixed at zero for the single-register forms,
    // which is what leaves the pair forms (`LDXP`, `STXP`) refused rather than
    // run as something they are not.
    if word & 0x3f80_7c00 == 0x0800_7c00 {
        let size = (word >> 30) & 0x3;
        let load = (word >> 22) & 1 == 1;
        let rs = ((word >> 16) & 0x1f) as u8;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rt = (word & 0x1f) as u8;
        let width = 1u8 << size;
        return Ok(if load {
            check_gpr_or_zero(rt, offset)?;
            check_gpr_or_sp(rn, offset)?;
            Arm64Instruction::LoadExclusive { rt, rn, width }
        } else {
            check_gpr_or_zero(rs, offset)?;
            check_gpr_or_zero(rt, offset)?;
            check_gpr_or_sp(rn, offset)?;
            Arm64Instruction::StoreExclusive { rs, rt, rn, width }
        });
    }

    // Data-processing (1 source): `sf 1 0 11010110 opcode2 opcode Rn Rd`.
    // The run reached `rbit w8, w24` at code offset 228 and the whole group was
    // absent, so every word in it was a refusal. `opcode2` must be 00000: the
    // other values are the pointer-authentication forms, which are not in this
    // subset. Register 31 is the zero register in both positions, since these
    // forms take a register operand and a register destination.
    if word & 0x7fff_0000 == 0x5ac0_0000 {
        let wide = (word >> 31) & 1 == 1;
        let opcode = (word >> 10) & 0x3f;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rd = (word & 0x1f) as u8;
        // `opcode` 000010 and 000011 are the pair the width decides between:
        // at 64 bits they are REV32 and REV, and at 32 bits 000010 is REV while
        // 000011 is unallocated. The rest are the same at both widths.
        let operation = match (wide, opcode) {
            (_, 0b000000) => OneSourceOperation::ReverseBits,
            (_, 0b000001) => OneSourceOperation::ReverseBytesInHalfwords,
            (true, 0b000010) => OneSourceOperation::ReverseBytesInWords,
            (true, 0b000011) | (false, 0b000010) => OneSourceOperation::ReverseBytes,
            (_, 0b000100) => OneSourceOperation::CountLeadingZeros,
            (_, 0b000101) => OneSourceOperation::CountLeadingSignBits,
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rd, offset)?;
        return Ok(Arm64Instruction::OneSource {
            rd,
            rn,
            operation,
            wide,
        });
    }

    // `CAS`: `sz 001000 1 L 1 Rs o0 11111 Rn Rt`. The ordering bits are hints at
    // one thread, so only the shape and the registers matter here.
    //
    // The mask fixes bits 29:24 at `001000`, bit 23 at one, bit 21 at one and
    // bits 15:10 at `11111`. Bit 23 and bit 21 are what keep the neighbouring
    // groups out: `LDXR`'s `0x085f7c00` and `STXR`'s `0x08107c00` carry
    // `001000` at 29:24 and `11111` at 15:10 with bit 23 clear, so a mask that
    // stopped there would take them for a CAS whose `Rs` is whatever those words
    // hold - 31 in the image's `ldxr x0, [x2]`, which is the stack pointer's
    // slot in the frame - and a word with bit 21 clear belongs to the pair
    // group, which this decoder does not implement.
    //
    // The mask leaves `L` (bit 22) and `o0` (bit 15) out, and those two bits are
    // the whole difference between CAS, CASA, CASL and CASAL. All four are
    // allocated: capstone 5.0.7 reads `0x88a0fc41` as `casl w0, w1, [x2]`. The
    // ordering is a hint at one thread, so all four compare and swap the same
    // way, and this arm refused CASL until it was measured - on the belief that
    // release without acquire was unallocated, which was a belief about the
    // encoding rather than a check of it.
    if word & 0x3fa0_7c00 == 0x08a0_7c00 {
        let wide = (word >> 30) & 0x3 == 0b11;
        let rs = ((word >> 16) & 0x1f) as u8;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rt = (word & 0x1f) as u8;
        check_gpr_or_zero(rs, offset)?;
        check_gpr_or_zero(rt, offset)?;
        check_gpr_or_sp(rn, offset)?;
        return Ok(Arm64Instruction::CompareAndSwap { rs, rt, rn, wide });
    }

    // `SWP`: the atomic memory operations group, `size 111000 A R 1 Rs o3 opc 00
    // Rn Rt`. `o3` (bit 15) set with `opc` 000 is the swap; the same `opc` with
    // `o3` clear is the `LDADD` family, so that one bit is what separates them
    // and it is in the mask rather than checked afterwards.
    //
    // `A` and `R` are the acquire and release bits. They are hints at one
    // thread - there is nothing to order against - which is the reasoning the
    // CAS arm above records, so all four orderings lower the same way and the
    // mask ignores both bits.
    if word & 0x3f20_fc00 == 0x3820_8000 {
        let size = (word >> 30) & 0x3;
        let rs = ((word >> 16) & 0x1f) as u8;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rt = (word & 0x1f) as u8;
        check_gpr_or_zero(rs, offset)?;
        check_gpr_or_zero(rt, offset)?;
        check_gpr_or_sp(rn, offset)?;
        return Ok(Arm64Instruction::Swap {
            rs,
            rt,
            rn,
            width: 1 << size,
        });
    }

    // `SBFM`/`BFM`/`UBFM`: `sf opc 100110 N immr imms Rn Rd`.
    //
    // `N` must equal `sf`, and `opc` picks the operation. `sxtw x2, w0` - the
    // first bitfield word main executes - is the signed form with a field that
    // spans the whole 32-bit source.
    if word & 0x1f80_0000 == 0x1300_0000 {
        let wide = (word >> 31) & 1 == 1;
        if ((word >> 22) & 1 == 1) != wide {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        let op = match (word >> 29) & 0x3 {
            0b00 => BitfieldOperation::Signed,
            0b01 => BitfieldOperation::Insert,
            0b10 => BitfieldOperation::Unsigned,
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        let rd = (word & 0x1f) as u8;
        let rn = ((word >> 5) & 0x1f) as u8;
        let immr = ((word >> 16) & 0x3f) as u8;
        let imms = ((word >> 10) & 0x3f) as u8;
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        return Ok(Arm64Instruction::Bitfield {
            rd,
            rn,
            immr,
            imms,
            op,
            wide,
        });
    }

    // `MSR TPIDR_EL0, Xt` and its second thread pointer: the system group with
    // `L` clear and a register this engine models as writable guest state.
    if word & 0xffc0_0000 == 0xd500_0000 && (word >> 21) & 1 == 0 {
        let op0 = (word >> 19) & 0x3;
        let op1 = (word >> 16) & 0x7;
        let crn = (word >> 12) & 0xf;
        let crm = (word >> 8) & 0xf;
        let op2 = (word >> 5) & 0x7;
        let register = match (op0, op1, crn, crm, op2) {
            (3, 3, 13, 0, 2) => Some(SystemRegister::ThreadPointerEl0),
            // TPIDR2_EL0 has no field in the context, so a write to it is
            // refused rather than silently dropped.
            _ => None,
        };
        if let Some(register) = register {
            let rt = (word & 0x1f) as u8;
            check_gpr_or_zero(rt, offset)?;
            return Ok(Arm64Instruction::WriteSystemRegister { rt, register });
        }
    }

    // `DC ZVA, Xt` in the system group: `1101 0101 00 0 01 011 0111 0100 001 Rt`.
    if word & 0xffff_ffe0 == 0xd50b_7420 {
        let rt = (word & 0x1f) as u8;
        check_gpr_or_zero(rt, offset)?;
        return Ok(Arm64Instruction::DataCacheZero { rt });
    }

    // Conditional compare, both forms: `sf op S 11010010 operand cond 10 Rn o3
    // nzcv` for the immediate form and `... cond 00 Rn o3 nzcv` for the register
    // one. Bit 30 is the operation: set is `CCMP`, which subtracts, and clear is
    // `CCMN`, which adds.
    //
    // The class is bits 28..21 = `11010010` with S (bit 29) set and o3 (bit 4)
    // clear. Testing those bits rather than a fixed slice of the word is what
    // makes both operations and both widths decode: an earlier form of this
    // check carried bit 30 in its constant, so `CCMN` - the form this image
    // actually uses - never decoded at all.
    if (word >> 21) & 0xff == 0xd2 && (word >> 29) & 1 == 1 && (word >> 4) & 1 == 0 {
        let immediate = (word >> 10) & 0x3 == 0b10;
        if !immediate && (word >> 10) & 0x3 != 0b00 {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        let rn = ((word >> 5) & 0x1f) as u8;
        // In the immediate form this field is the five-bit unsigned immediate,
        // not a register: 31 means compare against 31, never against the zero
        // register, so it is not checked as a register at all.
        let operand = ((word >> 16) & 0x1f) as u8;
        // Condition codes 1110 and 1111 are AL/NV here; both compare
        // unconditionally, which is what `condition_code` maps them to.
        let cond = condition_code((word >> 12) & 0xf)
            .ok_or(TranslationError::UnsupportedInstruction { word, offset })?;
        check_gpr_or_zero(rn, offset)?;
        if !immediate {
            check_gpr_or_zero(operand, offset)?;
        }
        return Ok(Arm64Instruction::ConditionalCompare {
            rn,
            rm: operand,
            cond,
            nzcv: (word & 0xf) as u8,
            subtract: (word >> 30) & 1 == 1,
            immediate,
            wide: (word >> 31) & 1 == 1,
        });
    }

    // STP/LDP of a vector register pair: `opc 101 1 0 mode L imm7 Rt2 Rn Rt`.
    //
    // This is the group the census calls "loads and stores" and the one the
    // image stops on at 0x264ba4. Its `opc` names the element width the way the
    // scalar pair's `size` does, except that `opc` `11` is unallocated rather
    // than a third width.
    if word & 0x3e00_0000 == 0x2c00_0000 {
        let opc = (word >> 30) & 0x3;
        let width: u8 = match opc {
            0b00 => 4,
            0b01 => 8,
            0b10 => 16,
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        let mode = match (word >> 23) & 0x3 {
            // LDNP/STNP. The non-temporal hint is deliberately dropped: the
            // bridge cannot honour it, and the values moved are identical.
            0b00 => AddressMode::Offset,
            0b01 => AddressMode::PostIndex,
            0b10 => AddressMode::Offset,
            0b11 => AddressMode::PreIndex,
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        let rt2 = ((word >> 10) & 0x1f) as u8;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rt = (word & 0x1f) as u8;
        // A vector register field is five bits and all thirty-two exist, so
        // there is nothing to refuse; the base may be SP, as for every load.
        check_gpr_or_sp(rn, offset)?;
        let scaled = sign_extend(u64::from((word >> 15) & 0x7f), 7) * i64::from(width);
        return Ok(Arm64Instruction::VectorLoadStorePair {
            rt,
            rt2,
            rn,
            offset: scaled,
            load: (word >> 22) & 1 != 0,
            mode,
            width,
        });
    }

    // STP/LDP integer pair with offset, pre-index, or post-index. `opc` 00 is
    // the 32-bit form and 10 the 64-bit one; the offset is scaled by the access
    // width, 4 and 8. `opc` 01 is LDPSW, which loads two sign-extended words
    // into 64-bit registers and has no store form, so it is refused rather than
    // guessed at. Bits 25:23 = 000 is the no-allocate pair (LDNP/STNP), which
    // this arm has never carried.
    if word & 0x3e00_0000 == 0x2800_0000 {
        let opc = (word >> 30) & 0x3;
        let width = match opc {
            0b00 => 4u8,
            0b10 => 8,
            // `LDPSW`: the signed-word form of the same row. It is its own
            // instruction rather than a flag, because a flag every construction
            // site has to remember is how a zero-extending path goes unnoticed.
            0b01 => 4u8,
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        let mode = match (word >> 23) & 0x3 {
            0b01 => AddressMode::PostIndex,
            0b10 => AddressMode::Offset,
            0b11 => AddressMode::PreIndex,
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        let rt2 = ((word >> 10) & 0x1f) as u8;
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rt2, offset)?;
        check_gpr_or_sp(rn, offset)?;
        let pair_offset = sign_extend(u64::from((word >> 15) & 0x7f), 7) * i64::from(width);
        if opc == 0b01 {
            return Ok(Arm64Instruction::LoadStorePairSigned {
                rt: rd,
                rt2,
                rn,
                offset: pair_offset,
                mode,
            });
        }
        return Ok(Arm64Instruction::LoadStorePair {
            rt: rd,
            rt2,
            rn,
            offset: pair_offset,
            load: (word >> 22) & 1 != 0,
            mode,
            width,
        });
    }

    // Register-offset byte, halfword, word and doubleword LDR/STR: the
    // address is the base plus an extended index register, optionally scaled
    // by the access size.
    // Bit 26 again: the register-offset SIMD and FP forms share these fields and
    // must not decode as the integer ones.
    if word & 0x3f20_0c00 == 0x3820_0800 || word & 0x3f20_0c00 == 0x3820_0400 {
        let size = (word >> 30) & 0x3;
        let opc = (word >> 22) & 0x3;
        let rm = ((word >> 16) & 0x1f) as u8;
        let extend = match (word >> 13) & 0x7 {
            0b010 => IndexExtend::Uxtw,
            0b011 => IndexExtend::Lsl,
            0b110 => IndexExtend::Sxtw,
            0b111 => IndexExtend::Sxtx,
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        let Some(kind) = register_offset_kind(size, opc) else {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        };
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_sp(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        return Ok(Arm64Instruction::LoadStoreRegisterOffset {
            rt: rd,
            rn,
            rm,
            width: 1u8 << size,
            extend,
            scale: (word >> 12) & 1 == 1,
            load: kind.loads(),
            signed: kind.is_signed(),
            narrow: kind.is_signed() && opc == 0b11,
            // Bits 11-10: 10 is the plain offset form, 01 the post-index one.
            post_index: (word >> 10) & 0x3 == 0b01,
        });
    }

    // Advanced SIMD and FP load and store, unsigned immediate: `size 111 V 01
    // opc imm12 Rn Rt`. `opc` is not a width selector, and reading it as one is
    // how every vector access in this engine came to have the wrong width: 00
    // stores, 01 loads, and 10 and 11 are the 128-bit store and load, which
    // exist only at size 00. `size` selects the width for the 00 and 01 forms:
    // 00 B, 01 H, 10 S, 11 D. The table here used to be keyed on `(size, opc >=
    // 2)`, which is neither of those things, so it was one row out for every
    // size and filed the 128-bit form under one byte.
    // The immediate is scaled by the access width, so the offset follows from
    // the same table and a wrong width puts the access at the wrong address as
    // well as moving the wrong number of bytes.
    // The mask pins bits 29..24 and nothing else: bit 21 is the top bit of
    // `imm12`, so including it refused every vector access whose immediate was
    // 0x800 or above. The integer unsigned-offset arm uses the same shape for
    // the same reason.
    if word & 0x3f00_0000 == 0x3d00_0000 {
        let size = (word >> 30) & 0x3;
        let opc = (word >> 22) & 0x3;
        let load = opc & 1 == 1;
        let width: Option<u8> = match (size, opc >= 0b10) {
            // opc 00 and 01: the widths the size field names.
            (_, false) => Some(1u8 << size),
            // opc 10 and 11: the 128-bit forms, allocated only at size 00.
            (0, true) => Some(16),
            // Every other combination is unallocated in the architecture, so it
            // falls through to the refusal rather than being filled in.
            _ => None,
        };
        if let Some(width) = width {
            let rn = ((word >> 5) & 0x1f) as u8;
            let rt = (word & 0x1f) as u8;
            check_gpr_or_sp(rn, offset)?;
            return Ok(Arm64Instruction::VectorLoadStore {
                rt,
                rn,
                offset: i64::from((word >> 10) & 0xfff) * i64::from(width),
                load,
                width,
            });
        }
    }

    // Advanced SIMD and FP load and store, unscaled immediate: `size 111 V 00
    // opc 0 imm9 00 Rn Rt`, the `LDUR`/`STUR` pair. The mask pins bits 29..24 to
    // 111100 - one bit apart from the unsigned-immediate form above, which is
    // 111101 - and pins bit 21 and bits 11..10 to zero, which is what makes
    // this form's immediate a nine-bit signed byte offset rather than a scaled
    // twelve-bit unsigned one.
    //
    // The width table is the same as the unsigned form's, because `opc` selects
    // the variant the same way: 00 stores, 01 loads, and 10 and 11 are the
    // 128-bit store and load, which the architecture allocates only at size 00.
    // The offset is *not* scaled here: the page's decode is
    // `offset = SignExtend(imm9)`, so the same imm9 means a different address at
    // every width.
    //
    // There is no writeback at all in this form. The pre-index form this engine
    // already lowers moves the base; this one must leave it exactly where it
    // was, and the test asserts the base beside the value for that reason.
    if word & 0x3f20_0c00 == 0x3c00_0000 {
        let size = (word >> 30) & 0x3;
        let opc = (word >> 22) & 0x3;
        let load = opc & 1 == 1;
        let width: Option<u8> = match (size, opc >= 0b10) {
            (_, false) => Some(1u8 << size),
            (0, true) => Some(16),
            _ => None,
        };
        if let Some(width) = width {
            let imm9 = (word >> 12) & 0x1ff;
            // Sign-extend the nine bits the field carries.
            let offset_value = i64::from(((imm9 << 23) as i32) >> 23);
            let rn = ((word >> 5) & 0x1f) as u8;
            let rt = (word & 0x1f) as u8;
            check_gpr_or_sp(rn, offset)?;
            return Ok(Arm64Instruction::VectorLoadStore {
                rt,
                rn,
                offset: offset_value,
                load,
                width,
            });
        }
    }

    // Advanced SIMD and FP load and store, register offset: `size 111 V 00 opc
    // 1 Rm option S 10 Rn Rt`. Bit 21 is set here and clear in both immediate
    // forms, and bits 11..10 are 10, which together are what separate this
    // shape from the two above.
    //
    // `option` is the extension: 010 UXTW, 011 LSL, 110 SXTW, 111 SXTX, and the
    // other four encodings are unallocated. `S` scales the **index** by the
    // access width, so `str s0, [x0, x3, lsl #2]` is `x3 * 4` - a lowering that
    // shifted the base instead would be right only when the index is zero.
    //
    // `Rm` of 31 is `xzr`, which means an offset of zero. It is accepted here
    // and resolved in the backend, because reading `xzr` as a general register
    // produces an address built from nothing.
    if word & 0x3f20_0c00 == 0x3c20_0800 {
        let size = (word >> 30) & 0x3;
        let opc = (word >> 22) & 0x3;
        let load = opc & 1 == 1;
        let width: Option<u8> = match (size, opc >= 0b10) {
            (_, false) => Some(1u8 << size),
            (0, true) => Some(16),
            _ => None,
        };
        let extend = match (word >> 13) & 0x7 {
            0b010 => IndexExtend::Uxtw,
            0b011 => IndexExtend::Lsl,
            0b110 => IndexExtend::Sxtw,
            0b111 => IndexExtend::Sxtx,
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        if let Some(width) = width {
            let shift = if (word >> 12) & 1 == 1 {
                width.trailing_zeros() as u8
            } else {
                0
            };
            let rm = ((word >> 16) & 0x1f) as u8;
            let rn = ((word >> 5) & 0x1f) as u8;
            let rt = (word & 0x1f) as u8;
            check_gpr_or_sp(rn, offset)?;
            check_gpr_or_zero(rm, offset)?;
            return Ok(Arm64Instruction::VectorLoadStoreRegisterOffset {
                rt,
                rn,
                rm,
                width,
                load,
                extend,
                shift,
            });
        }
    }

    // `CMEQ Vd.16B, Vn.16B, #0`, the compare-against-zero the string loops use
    // to turn a lane into a mask. The mask fixes the 16-byte arrangement - `Q`
    // 1 and `size` 00 - and every other field of the two-register form, so the
    // other arrangements refuse until each has its own test.
    // `Q` is free here: the mask leaves bit 30 out, so both the 16-byte and the
    // 8-byte arrangement decode. `U` and the two-bit operation selector stay
    // fixed, because the neighbouring forms are the other three comparisons
    // against zero and each needs its own lowering.
    if word & 0xbfff_fc00 == 0x0e20_9800 {
        let q = (word >> 30) & 1 == 1;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rd = (word & 0x1f) as u8;
        return Ok(Arm64Instruction::VectorCompareZero { rd, rn, q });
    }

    // LSE atomic memory operations, `LDADD` family: `size 111 V 00 A R 1 Rs o3
    // opc 00 Rn Rt`. This mask fixes V = 0, o3 = 0, opc = 000 (add) and the two
    // low bits, and leaves `size`, `A`, `R` and the registers free. The other
    // seven operations in the family - and the store form - are refused by name
    // until each has its own test.
    if word & 0x3e20_fc00 == 0x3820_0000 {
        let size = word >> 30;
        if matches!(size, 2 | 3) {
            let acquire = (word >> 23) & 1 == 1;
            let release = (word >> 22) & 1 == 1;
            let rs = ((word >> 16) & 0x1f) as u8;
            let rn = ((word >> 5) & 0x1f) as u8;
            let rt = (word & 0x1f) as u8;
            return Ok(Arm64Instruction::AtomicLoadAdd {
                rt,
                rn,
                rs,
                width: if size == 2 { 4 } else { 8 },
                acquire,
                release,
            });
        }
        return Err(TranslationError::UnsupportedInstruction { word, offset });
    }

    // Advanced SIMD load/store register, immediate pre-index: `size 111 V 00
    // opc imm9 11 Rn Rt`. The mask fixes the 128-bit load (`opc` 11, `size` 00)
    // and the pre-index bits 11:10, and leaves `imm9`, `Rn` and `Rt` free. The
    // post-index and unsigned-offset forms of the same group have different
    // bits there and refuse until each has its own test.
    if word & 0xff00_0000 == 0x3c00_0000 && matches!((word >> 10) & 0x3, 0b01 | 0b11) {
        // `size` 00 with `opc` 10 is the 128-bit store and `opc` 11 the 128-bit
        // load; `idx` 11 is pre-index and 01 post-index. The byte rows (`opc` 00
        // and 01) and the unsigned-offset and unscaled forms (`idx` 00 and 10)
        // are not this row: the offset form is `VectorLoadStore`'s, and the rest
        // are rows this decoder has not measured, so they refuse rather than
        // being answered as the row beside them.
        let (store, post) = match ((word >> 22) & 0x3, (word >> 10) & 0x3) {
            (0b10, 0b11) => (true, false),
            (0b11, 0b11) => (false, false),
            (0b10, 0b01) => (true, true),
            (0b11, 0b01) => (false, true),
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        let imm9 = ((word >> 12) & 0x1ff) as i64;
        // Sign-extend the nine bits: the field is signed, so an offset above
        // 0xff is negative.
        let offset = (imm9 << 55) >> 55;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rt = (word & 0x1f) as u8;
        check_gpr_or_sp(rn, offset as usize)?;
        return Ok(Arm64Instruction::VectorWriteback {
            rt,
            rn,
            offset,
            store,
            post,
        });
    }

    // `SHRN Vd.8B, Vn.8H, #shift`, the narrowing shift glibc's string routines
    // use. The mask fixes every field of this one arrangement - `Q` 0, `U` 0,
    // `immh` 0001 (source 8H, destination 8B) and the SHRN opcode - and leaves
    // only `immb`'s three bits, `Rn` and `Rd` free. The other arrangements
    // narrow between different widths, and a width read one row out moves the
    // wrong bits into the wrong lanes with no fault.
    //
    // The immediate is seven bits, `immh:immb`; with `immh` fixed at 0001 the
    // shift is `16 - (8 + immb)`.
    if word & 0xfff8_fc00 == 0x0f08_8400 {
        let rn = ((word >> 5) & 0x1f) as u8;
        let rd = (word & 0x1f) as u8;
        let shift = 8 - ((word >> 16) & 0x7) as u8;
        return Ok(Arm64Instruction::NarrowShift { rd, rn, shift });
    }

    // Advanced SIMD three different lengths: `ADDHN`, `SUBHN`, `RADDHN` and
    // `RSUBHN`, encoded `0 Q U 01110 size 1 Rm opcode 00 Rn Rd`. The mask fixes
    // bit 31, the class field `01110`, bit 21, and the opcode's bits 15, 14 and
    // 12; it leaves `Q` (which half of the destination), `U` (rounding), `size`
    // and bit 13 (add against subtract) free, so exactly the four mnemonics in
    // this family decode and the rest of the class - the multiply-long group,
    // whose opcodes differ - falls through to the refusal.
    //
    // `size` 11 is a reserved row, not a fourth width: the encoding row marks it
    // undefined. It is refused inside this branch rather than by the tail, so a
    // word carrying it is reported as this family's reserved encoding instead of
    // reading as an unknown class, and so no arrangement can be invented for it.
    if word & 0x9f20_dc00 == 0x0e20_4000 {
        let size = (word >> 22) & 0x3;
        if size == 0b11 {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        let q = (word >> 30) & 1 == 1;
        let rm = ((word >> 16) & 0x1f) as u8;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rd = (word & 0x1f) as u8;
        return Ok(Arm64Instruction::NarrowArithmetic {
            rd,
            rn,
            rm,
            q,
            size: (1 << size) as u8,
            subtract: (word >> 13) & 1 == 1,
            round: (word >> 29) & 1 == 1,
        });
    }

    // Advanced SIMD load multiple structures, the two forms glibc's string
    // routines use: `LD1 {Vt.16B}, [Xn]` and `LD1 {Vt.16B}, [Xn], #16`. The
    // masks fix every field of both encodings - the 16-byte arrangement, one
    // register, and bit 23, which is the writeback and the only bit that
    // separates them - and leave only `Rn` and `Rt` free, so any other
    // arrangement in the space falls through to the refusal instead of being
    // read as one of these.
    // The post-index mask leaves bits 20..16 free, because that field is `Rm`:
    // 31 is the immediate form and any other register is the register form.
    // The same class and the same two forms with `opcode` 1010, which ARM's A64
    // instruction set names the two-register variant. The masks fix the opcode,
    // `size` 00 (`.16B`) and bit 22, and leave `Q`, `Rn` and `Rt` free; the
    // post-index mask leaves bits 20..16 free because that field is `Rm`.
    if word & 0xbfff_fc00 == 0x0c40_a000 || word & 0xbfc0_fc00 == 0x0cc0_a000 {
        let rn = ((word >> 5) & 0x1f) as u8;
        let rt = (word & 0x1f) as u8;
        let writeback = (word >> 23) & 1 == 1;
        let rm = ((word >> 16) & 0x1f) as u8;
        let index = if writeback && rm != 31 {
            check_gpr_or_zero(rm, offset)?;
            Some(rm)
        } else {
            None
        };
        check_gpr_or_sp(rn, offset)?;
        return Ok(Arm64Instruction::VectorLoadStructurePair {
            rt,
            rt2: (rt + 1) % 32,
            rn,
            writeback,
            index,
        });
    }

    if word & 0xffff_fc00 == 0x4c40_7000 || word & 0xffe0_fc00 == 0x4cc0_7000 {
        let rn = ((word >> 5) & 0x1f) as u8;
        let rt = (word & 0x1f) as u8;
        let writeback = (word >> 23) & 1 == 1;
        // In the post-index encoding bits 20..16 are `Rm`: 31 means the
        // immediate form, which advances by the bytes moved, and any other
        // register means the base advances by that register's value.
        let rm = ((word >> 16) & 0x1f) as u8;
        let index = if writeback && rm != 31 {
            check_gpr_or_zero(rm, offset)?;
            Some(rm)
        } else {
            None
        };
        check_gpr_or_sp(rn, offset)?;
        return Ok(Arm64Instruction::VectorLoadStructure {
            rt,
            rn,
            bytes: 16,
            writeback,
            index,
        });
    }

    // Advanced SIMD modified immediate: `MOVI`/`MVNI` against a pattern the
    // encoding carries as an eight-bit field plus a mode. The expansion is the
    // architecture's `AdvSIMDExpandImm`, and getting it half right produces
    // plausible wrong vectors - a memset that fills with the wrong byte runs
    // silently - so the modes it does not cover are refused rather than guessed.
    if word & 0x9f00_0400 == 0x0f00_0400 && (word >> 19) & 0xf == 0 {
        let q = (word >> 30) & 1 == 1;
        let op = (word >> 29) & 1 == 1;
        let cmode = (word >> 12) & 0xf;
        let imm8 = ((((word >> 16) & 0x7) << 5) | ((word >> 5) & 0x1f)) as u8;
        let rd = (word & 0x1f) as u8;
        if let Some(pattern) = advsimd_expand_imm(op, cmode, imm8) {
            return Ok(Arm64Instruction::VectorModifiedImmediate { rd, q, pattern });
        }
        return Err(TranslationError::UnsupportedInstruction { word, offset });
    }

    // Advanced SIMD copy, element form: `DUP Vd.<T>, Vn.<T>[index]`, which
    // reads one lane of a vector register. Bits 15-10 are `000001` here, so the
    // mask carries bit 10 and the value does not: the general form below has
    // `000011` there and its mask is the same one bit higher. The two forms read
    // different register files, which is why they are two instructions.
    if word & 0x9f20_0c00 == 0x0e00_0400 && (word >> 21) & 1 == 0 {
        let q = (word >> 30) & 1 == 1;
        let imm5 = (word >> 16) & 0x1f;
        if imm5 == 0 {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        let size = imm5.trailing_zeros().min(3);
        let index = (imm5 >> (size + 1)) as u8;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rd = (word & 0x1f) as u8;
        return Ok(Arm64Instruction::VectorDuplicate {
            rd,
            rn,
            q,
            size: 1 << size,
            index,
        });
    }
    // Advanced SIMD copy: `DUP Vd.<T>, Vn.<T>[index]`, the broadcast a memset
    // uses to fill every lane with its byte. Bit 21 is clear here, which is what
    // separates this group from the three-same one below.
    if word & 0x9f20_0c00 == 0x0e00_0c00 && (word >> 21) & 1 == 0 {
        let q = (word >> 30) & 1 == 1;
        let imm5 = (word >> 16) & 0x1f;
        // imm5's lowest set bit selects the element size. imm5 = 0 has no lowest
        // set bit, so the word is unallocated rather than a copy of any size.
        if imm5 == 0 {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        let size = imm5.trailing_zeros().min(3);
        let rn = ((word >> 5) & 0x1f) as u8;
        let rd = (word & 0x1f) as u8;
        // This arm is the general form: `Rn` is a `W`/`X` register, not a vector
        // lane, and the element size comes from imm5 with no index. Reading `Rn`
        // as a vector register here is what made `strchr` splat an uninitialised
        // register and answer the terminator for every needle.
        return Ok(Arm64Instruction::VectorDuplicateGeneral {
            rd,
            rn,
            q,
            size: 1 << size,
        });
    }

    // Advanced SIMD `EXT`: `0 Q 10 01110 size 0 Rm 0 imm4 0 Rn Rd`. It sits
    // beside the three-same group and differs in three fixed bits - 21, 15 and
    // 10 are clear - with its immediate in the opcode field's low four bits.
    // Decoded before three-same because the word would otherwise be read as the
    // operation that shares those bits: an `ext` with `imm4` 3 presents as the
    // EOR encoding, and an instruction decoded as a plausible neighbour runs and
    // computes something instead of stopping.
    if word & 0xbf20_8400 == 0x2e00_0000 {
        let q = (word >> 30) & 1 == 1;
        let rm = ((word >> 16) & 0x1f) as u8;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rd = (word & 0x1f) as u8;
        let imm4 = ((word >> 11) & 0xf) as u8;
        // The window is the `Q`-sized half of the two sources, so an offset at
        // or past its length is unallocated rather than a second lap round.
        let window = if q { 16 } else { 8 };
        if u32::from(imm4) >= window {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        return Ok(Arm64Instruction::VectorExtract {
            rd,
            rn,
            rm,
            q,
            imm4,
        });
    }

    // Advanced SIMD three same: `0 Q U 01110 size 1 Rm opcode 1 Rn Rd`.
    if word & 0x9f20_0400 == 0x0e20_0400 && (word >> 21) & 1 == 1 {
        let q = (word >> 30) & 1 == 1;
        let u = (word >> 29) & 1;
        let size = (word >> 22) & 0x3;
        let opcode = (word >> 11) & 0x1f;
        let rm = ((word >> 16) & 0x1f) as u8;
        let rn = ((word >> 5) & 0x1f) as u8;
        let rd = (word & 0x1f) as u8;
        // The key is `(u, opcode, size)`, not `(u, opcode)`: for the logical
        // opcodes the architecture reuses the size field as part of the
        // operation selector, so size 00 is AND/EOR, 01 BIC/BSL, 10 ORR/BIT and
        // 11 ORN/BIF. Keying on `(u, opcode)` alone made size 00 AND decode as
        // Eor and size 01 BIC decode as Orr - a plausible, wrong instruction,
        // lowered and executed, rather than an unsupported one.
        //
        // The rule this table was written to, after three tables in one night
        // were keyed on a subset of the fields that select the operation: list
        // every field the encoding carries and say, for each, whether it is in
        // the key, in the value, or deliberately ignored - and if it is ignored,
        // why. The field that goes missing is always one the surrounding arms
        // have already consumed, so it looks accounted for.
        let op = match (u, opcode, size) {
            (0, 0b00011, 0b00) => VectorOperation::And,
            (1, 0b00011, 0b00) => VectorOperation::Eor,
            (0, 0b00011, 0b10) => VectorOperation::Orr,
            (0, 0b00011, 0b01) => VectorOperation::Bic,
            // `size` 10 with U 1 is BIT, the third operand of which is the
            // destination itself: `Vd = (Vd & ~Vm) | (Vn & Vm)`.
            (1, 0b00011, 0b10) => VectorOperation::Bit,
            // UMAXP: opcode 10100 with U 1, at every size.
            (1, 0b10100, _) => VectorOperation::UnsignedMaxPairwise,
            // CMHS is the unsigned form at every size. The signed CMGE beside it
            // has no variant in the enum yet, so it refuses below rather than
            // borrowing the unsigned one.
            (1, 0b00111, _) => VectorOperation::CompareGreaterEqualUnsigned,
            // UMIN and UMAX at eight- and sixteen-bit lanes. `size` 11 is
            // undefined for both, and `size` 10 (32-bit lanes) is left to the
            // refusal until a lowering for it exists: the host has no unsigned
            // 32-bit minimum, so it is a scalar loop that has not been written.
            (1, 0b01101, 0b00 | 0b01) => VectorOperation::UnsignedMin,
            (1, 0b01100, 0b00 | 0b01) => VectorOperation::UnsignedMax,
            (0, 0b10000, _) => VectorOperation::Add,
            (1, 0b10000, _) => VectorOperation::Sub,
            (1, 0b10001, _) => VectorOperation::CompareEqual,
            (0, 0b00001, _) => VectorOperation::SignedSaturatingAdd,
            (1, 0b00001, _) => VectorOperation::UnsignedSaturatingAdd,
            // UQSUB and UABD at eight- and sixteen-bit lanes. `size` 11 is
            // undefined for both; `size` 10 stays refused until a 32-bit form
            // exists, which for UQSUB would need SSE4.1 and for UABD a lane loop.
            (1, 0b00101, 0b00 | 0b01) => VectorOperation::UnsignedSaturatingSub,
            (1, 0b01110, 0b00 | 0b01) => VectorOperation::UnsignedAbsoluteDifference,
            // `size` 11 is undefined and `size` 10 is left to the refusal.
            (1, 0b00100, 0b00 | 0b01) => VectorOperation::UnsignedHalvingSub,
            // `size` 11 is undefined and `size` 10 is left to the refusal.
            (1, 0b01001, 0b00 | 0b01) => VectorOperation::UnsignedShiftLeft,
            (1, 0b01011, 0b00 | 0b01) => VectorOperation::UnsignedRoundingShiftLeft,
            // ORN is the fourth selector of the logical group: `size` 11 there
            // is an operation, not a lane width.
            (0, 0b00011, 0b11) => VectorOperation::Orn,
            // ADDP and UMINP read the concatenation of the two sources. `size`
            // 11 is undefined for both, and `size` 10 stays refused: the host
            // has a 32-bit pairwise minimum and no 32-bit pairwise add.
            (0, 0b10111, 0b00 | 0b01) => VectorOperation::AddPairwise,
            // UMINP's opcode 10101 sits beside UMAXP's 10100, which is mapped
            // just above to UnsignedMaxPairwise: the two differ in one bit and
            // the engine already lowers the neighbour, so the pair is read as
            // min and max of the same family.
            (1, 0b10101, 0b00 | 0b01) => VectorOperation::UnsignedMinPairwise,
            // Everything else in this group is refused by name: the engine has
            // no vector unit for it, and an unknown operation must stop the
            // block rather than run as a no-op.
            _ => {
                return Err(TranslationError::UnsupportedInstruction { word, offset });
            }
        };
        return Ok(Arm64Instruction::VectorThreeSame {
            rd,
            rn,
            rm,
            q,
            size: 1 << size,
            op,
        });
    }

    // Floating-point data processing: `sf 0 0 11110 type 1 ...`. The mask pins
    // bit 30, the group's `11110` and bit 21, which is set in every group here;
    // what it leaves free is `sf`, `type`, the ten bits at 20..10 and the two
    // register fields, and each of those is either in the key below or refused
    // on purpose.
    //
    // Bits 15..10 split the two groups apart: `10000` is the one-source group
    // and `000000` the conversion group, and they do not share a field layout.
    // In the one-source group `Rn` and `Rd` both index the vector file; in the
    // conversion group one of them names a GPR and which one is the row. That is
    // why the operand class is decided here, where the row is known, and carried
    // in the variant rather than recomputed downstream from a bit.
    //
    // Six rows are modelled, the ones the image and its mirror directions need.
    // Every other row in both groups refuses: the FP16 rows (`type` 11), the
    // whole `sf=1` half of the one-source group, which the architecture leaves
    // unallocated, `fmov w, s`, `fmov x, v.d[1]`, and every conversion that is
    // not a move. A refusal is the right answer for a row whose fields this
    // decoder has not measured, because a wrong operand class here moves the
    // value into the wrong register file without faulting.
    if word & 0x5f20_0000 == 0x1e20_0000 {
        let fp_type = (word >> 22) & 0x3;
        let group = (word >> 10) & 0x3f;
        // The one-source rows are two groups: `010000` carries `fmov` and
        // `fneg`, and `110000` carries `fabs`. Accepting only the first left the
        // two `fabs` words in busybox refused while `fneg` decoded.
        let form = if group == 0b010000 || group == 0b110000 {
            // One-source group: `fmov <Vd>.<T>, <Vn>.<T>`, opcode 000000. The
            // `sf=1` half is unallocated, and `type` 10 and 11 are the FP16 and
            // reserved rows.
            let opcode = (word >> 15) & 0x3f;
            // `type` names the precision of every row in this group: 00 is
            // single, 01 is double, 10 is unallocated and 11 is the FP16 row.
            // The half-precision rows stay refused: this engine has no
            // half-precision register file, so a word that names one has no
            // value it could compute.
            let double = match fp_type {
                0b00 => false,
                0b01 => true,
                _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
            };
            if sf == 0 && (opcode == 1 || opcode == 2) {
                // `fabs` and `fneg`: a sign-bit operation at either precision.
                let absolute = opcode == 1;
                return Ok(Arm64Instruction::FpNegate {
                    rd,
                    rn,
                    absolute,
                    double,
                });
            }
            if sf == 0 && ((opcode == 4 && double) || (opcode == 5 && !double)) {
                // `fcvt` between the two formats: `type` names the source
                // precision and the opcode names the destination, and each of
                // the two valid combinations is one direction. opcode 4 with
                // `type` 01 is a single destination, opcode 5 with `type` 00 a
                // double one. The other two combinations are unallocated and
                // fall through to the refusal below, rather than being answered
                // as the direction next to them.
                return Ok(Arm64Instruction::FpConvertFormat {
                    rd,
                    rn,
                    to_double: opcode == 5,
                });
            }
            if sf == 0 && opcode == 0 {
                Some((FpMoveForm::ScalarToScalar, if double { 8 } else { 4 }))
            } else {
                None
            }
        } else if (word >> 10) & 0x7 == 0b100 && (word >> 5) & 0x1f == 0 {
            // `fmov <Sd|Dd>, #imm8`: the immediate is in bits 20..13, `Rn` is
            // zero and bits 12..10 are 100. `type` selects the width the
            // expansion lands in, which is the whole of the difference between
            // the two rows.
            let double = match fp_type {
                0b00 => false,
                0b01 => true,
                _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
            };
            let imm8 = ((word >> 13) & 0xff) as u8;
            return Ok(Arm64Instruction::FpMoveImmediate {
                rd,
                value: fmov_immediate(imm8, double),
                double,
            });
        } else if (word >> 10) & 0x3 == 0b11 {
            // `fcsel`: the condition is the four bits above the group, and both
            // sources and the destination are registers of the row's precision.
            let double = match fp_type {
                0b00 => false,
                0b01 => true,
                _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
            };
            let Some(condition) = condition_code((word >> 12) & 0xf) else {
                return Err(TranslationError::UnsupportedInstruction { word, offset });
            };
            let rm = ((word >> 16) & 0x1f) as u8;
            return Ok(Arm64Instruction::FpConditionalSelect {
                rd,
                rn,
                rm,
                condition,
                double,
            });
        } else if (word >> 10) & 0x3f == 0b001000 {
            // Floating-point compare. Bit 3 selects the `#0.0` form, which names
            // no register in `Rm`; bit 4 selects the signaling `fcmpe`.
            if fp_type == 0b01 && word & 0x7 == 0 {
                // Bits 2..0 are reserved in this row and must be zero. A word
                // that sets one of them is not a compare, and decoding it as one
                // would run an instruction the architecture does not define.
                let with_zero = word & 0x8 != 0;
                let signaling = word & 0x10 != 0;
                let rm = if with_zero {
                    0
                } else {
                    ((word >> 16) & 0x1f) as u8
                };
                return Ok(Arm64Instruction::FpCompare {
                    rn,
                    rm,
                    with_zero,
                    signaling,
                });
            }
            None
        } else if (word >> 10) & 0x3 == 0b10 {
            // Two-source group: the low two bits of `group` are the group, and
            // the four above them are the opcode, so the group is asked of its
            // own two bits rather than of the whole field. `type` selects the
            // precision at 00 and 01; the FP16 and reserved rows are refused as
            // they are everywhere else.
            let double = match fp_type {
                0b00 => false,
                0b01 => true,
                _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
            };
            let opcode = (word >> 12) & 0xf;
            let op = match opcode {
                0b0000 => Some(FpArithmeticOperation::Mul),
                0b0001 => Some(FpArithmeticOperation::Div),
                0b0010 => Some(FpArithmeticOperation::Add),
                0b0011 => Some(FpArithmeticOperation::Sub),
                // 1000 is `fnmul`, a negated product; it is a different
                // operation and is refused rather than answered as a product.
                _ => None,
            };
            if let Some(op) = op {
                let rm = ((word >> 16) & 0x1f) as u8;
                return Ok(Arm64Instruction::FpArithmetic {
                    rd,
                    rn,
                    rm,
                    op,
                    double,
                });
            }
            None
        } else if group == 0 {
            // Conversion group: `sf`, `type`, `rmode` and `opcode` together name
            // the row, and no subset of them does.
            let rmode = (word >> 19) & 0x3;
            let opcode = (word >> 16) & 0x7;
            // The conversion rows that move a value between an integer and a
            // double, at both integer widths. The moves between the files are
            // below; the rounding conversions that are not these four
            // (`fcvtas`, `fcvtms` and the rest) stay refused.
            let converted = match (fp_type, rmode, opcode) {
                (0b01, 0b00, 0b010) => Some(FpConvertOperation::IntToFloatSigned),
                (0b01, 0b00, 0b011) => Some(FpConvertOperation::IntToFloatUnsigned),
                (0b01, 0b11, 0b000) => Some(FpConvertOperation::FloatToIntSigned),
                (0b01, 0b11, 0b001) => Some(FpConvertOperation::FloatToIntUnsigned),
                _ => None,
            };
            if let Some(op) = converted {
                return Ok(Arm64Instruction::FpConvert {
                    rd,
                    rn,
                    op,
                    wide: sf == 1,
                });
            }
            match (sf, fp_type, rmode, opcode) {
                // `fmov <Xd>, <Dn>` and `fmov <Wd>, <Sn>`: the low half of the
                // vector register out, at each width.
                (1, 0b01, 0b00, 0b110) => Some((FpMoveForm::ScalarToGpr, 8)),
                (0, 0b00, 0b00, 0b110) => Some((FpMoveForm::ScalarToGpr, 4)),
                // `fmov <Xd>, <Vn>.D[1]`: the high element out.
                (1, 0b10, 0b01, 0b110) => Some((FpMoveForm::ElementToGpr, 8)),
                // `fmov <Vd>.D[1], <Xn>`: the high element, low half kept.
                (1, 0b10, 0b01, 0b111) => Some((FpMoveForm::GprToElement, 8)),
                // `fmov <Sd>, <Wn>` and `fmov <Dd>, <Xn>`: a GPR into the low
                // bytes of a vector register, zero-filling above the width.
                (0, 0b00, 0b00, 0b111) => Some((FpMoveForm::GprToScalar, 4)),
                (1, 0b01, 0b00, 0b111) => Some((FpMoveForm::GprToScalar, 8)),
                _ => None,
            }
        } else {
            None
        };
        if let Some((form, width)) = form {
            return Ok(Arm64Instruction::FpMove {
                rd,
                rn,
                form,
                width,
            });
        }
        return Err(TranslationError::UnsupportedInstruction { word, offset });
    }

    // MRS Xt, <systemreg>: read a modelled system register.
    if word & 0xffe0_0000 == 0xd520_0000 {
        let register = match (
            (word >> 19) & 0x3,
            (word >> 16) & 0x7,
            (word >> 12) & 0xf,
            (word >> 8) & 0xf,
            (word >> 5) & 0x7,
        ) {
            (3, 3, 13, 0, 2) => SystemRegister::ThreadPointerEl0,
            (3, 3, 13, 0, 5) => SystemRegister::ThreadPointer2El0,
            (3, 3, 0, 0, 1) => SystemRegister::CacheTypeEl0,
            (3, 3, 0, 0, 7) => SystemRegister::DataCacheZeroIdEl0,
            (3, 3, 4, 4, 0) => SystemRegister::FloatingPointControl,
            (3, 3, 4, 4, 1) => SystemRegister::FloatingPointStatus,
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        check_gpr_or_zero(rd, offset)?;
        return Ok(Arm64Instruction::ReadSystemRegister { rd, register });
    }

    // CSEL/CSINC/CSINV/CSNEG, 32-bit and 64-bit. The condition field cannot be
    // AL or NV here: the architecture leaves 1110 and 1111 undefined for this
    // family, so those words stay unsupported rather than picking a side.
    let select_family = word & 0x7fe0_0000;
    if select_family == 0x1a80_0000 || select_family == 0x5a80_0000 {
        let condition = match condition_code((word >> 12) & 0xf) {
            Some(condition) => condition,
            None => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        // Bit 30 chooses the half of the family: clear is CSEL/CSINC, set is
        // CSINV/CSNEG. op2 (bits 11..10) only chooses within a half, and
        // op2 = 10 or 11 with bit 30 clear are reserved encodings.
        let op = match ((word >> 30) & 1, (word >> 10) & 0x3) {
            (0, 0) => SelectOp::Csel,
            (0, 1) => SelectOp::Csinc,
            (1, 0) => SelectOp::Csinv,
            (1, 1) => SelectOp::Csneg,
            _ => return Err(TranslationError::UnsupportedInstruction { word, offset }),
        };
        check_gpr_or_zero(rd, offset)?;
        check_gpr_or_zero(rn, offset)?;
        check_gpr_or_zero(rm, offset)?;
        if sf == 1 {
            return Ok(Arm64Instruction::ConditionalSelect {
                rd,
                rn,
                rm,
                condition,
                op,
            });
        }
        return Ok(Arm64Instruction::ConditionalSelect32 {
            rd,
            rn,
            rm,
            condition,
            op,
        });
    }

    // ADR: byte address of a PC-relative label. Same immediate field as ADRP,
    // but the result is the address itself rather than its page.
    if word >> 31 == 0 && word & 0x1f00_0000 == 0x1000_0000 {
        // ADR has no stack-pointer form: 31 is the zero register.
        check_gpr_or_zero(rd, offset)?;
        let immlo = u64::from((word >> 29) & 0x3);
        let immhi = u64::from((word >> 5) & 0x7ffff);
        let immediate = sign_extend((immhi << 2) | immlo, 21);
        return Ok(Arm64Instruction::Adr { rd, immediate });
    }

    // ADRP: page address of a PC-relative label.
    if word >> 31 == 1 && word & 0x1f00_0000 == 0x1000_0000 {
        // ADR has no stack-pointer form: 31 is the zero register.
        check_gpr_or_zero(rd, offset)?;
        let immlo = u64::from((word >> 29) & 0x3);
        let immhi = u64::from((word >> 5) & 0x7ffff);
        let pages = sign_extend((immhi << 2) | immlo, 21);
        return Ok(Arm64Instruction::Adrp {
            rd,
            immediate: pages * 0x1000,
        });
    }

    // CBZ/CBNZ and branch patterns are intentionally accepted only above.
    Err(TranslationError::UnsupportedInstruction { word, offset })
}

fn decode_shift(bits: u32) -> Shift {
    match bits {
        0 => Shift::Lsl,
        1 => Shift::Lsr,
        2 => Shift::Asr,
        _ => unreachable!("caller checks the encoding"),
    }
}

pub(crate) fn sign_extend(value: u64, bits: u32) -> i64 {
    let shift = 64 - bits;
    ((value << shift) as i64) >> shift
}

/// Expand a logical-immediate field into its bitmask, or `None` when the
/// encoding is reserved. This is the ARM `DecodeBitMasks` expansion for the
/// immediate forms: the element size comes from `N:NOT(imms)`, the pattern is
/// `S + 1` ones rotated right by `R`, and that element repeats to fill the
/// register.
/// Expand an Advanced SIMD modified immediate into the 64-bit pattern both
/// halves of the register take.
///
/// `cmode` 0000-0111 with its low bit set is ORR/BIC (immediate) rather than
/// MOVI/MVNI, and 1111 is the floating-point form; neither is this engine's
/// business, and both answer `None` rather than a guess. The patterns here were
/// checked against the disassembler's own expansion for every `cmode` and both
/// values of `op`, which is why the shifts read the way they do.
fn advsimd_expand_imm(op: bool, cmode: u32, imm8: u8) -> Option<u64> {
    let value = u64::from(imm8);
    // `MVNI` is the complement of the pattern `MOVI` would produce, except in
    // the two-byte-element mode where the bit is part of the pattern itself.
    let invert = |pattern: u64| if op { !pattern } else { pattern };
    let replicate = |element: u64, size: u32| {
        let mut out = 0u64;
        let mut shift = 0;
        while shift < 64 {
            out |= element << shift;
            shift += size;
        }
        out
    };
    let pattern = match cmode {
        // 32-bit elements, the eight bits shifted by 0, 8, 16 or 24.
        0x0 | 0x2 | 0x4 | 0x6 => replicate(value << (8 * (cmode >> 1)), 32),
        // 16-bit elements.
        0x8 | 0xa => replicate(value << (8 * (cmode & 1)), 16),
        // `MSL`: the eight bits at 8 or 16, with the low bits set.
        0xc => replicate((value << 8) | 0xff, 32),
        0xd => replicate((value << 16) | 0xffff, 32),
        // The byte and bit patterns. With `op` set this mode is still MOVI: the
        // bit selects the bit-to-byte expansion rather than the complement.
        0xe => {
            if op {
                let mut out = 0u64;
                for bit in 0..8 {
                    if imm8 >> bit & 1 == 1 {
                        out |= 0xff << (bit * 8);
                    }
                }
                out
            } else {
                replicate(value, 8)
            }
        }
        _ => return None,
    };
    Some(match cmode {
        0xe if op => pattern,
        _ => invert(pattern),
    })
}

fn decode_logical_immediate(n: u32, immr: u32, imms: u32, datasize: u32) -> Option<u64> {
    let combined = (n << 6) | (!imms & 0x3f);
    if combined == 0 {
        return None;
    }
    let len = 31 - combined.leading_zeros();
    let esize = 1u32 << len;
    if datasize < esize {
        return None;
    }
    let levels = esize - 1;
    let s = imms & levels;
    if s == levels {
        return None;
    }
    let r = immr & levels;
    let element_mask = if esize == 64 {
        u64::MAX
    } else {
        (1u64 << esize) - 1
    };
    let welem = (1u64 << (s + 1)) - 1;
    let rotated = if r == 0 {
        welem
    } else {
        ((welem >> r) | (welem << (esize - r))) & element_mask
    };
    let mut mask = 0u64;
    let mut shift = 0;
    while shift < datasize {
        mask |= rotated << shift;
        shift += esize;
    }
    Some(mask)
}

fn check_gpr(register: u8, offset: usize) -> Result<(), TranslationError> {
    if !supported_gpr(register) {
        return Err(TranslationError::UnsupportedRegister { register, offset });
    }
    Ok(())
}

fn check_gpr_or_zero(register: u8, offset: usize) -> Result<(), TranslationError> {
    if register == 31 || supported_gpr(register) {
        Ok(())
    } else {
        Err(TranslationError::UnsupportedRegister { register, offset })
    }
}

fn check_gpr_or_sp(register: u8, offset: usize) -> Result<(), TranslationError> {
    check_gpr_or_zero(register, offset)
}

fn check_registers(registers: &[u8], offset: usize) -> Result<(), TranslationError> {
    for &register in registers {
        if !supported_gpr(register) {
            return Err(TranslationError::UnsupportedRegister { register, offset });
        }
    }
    Ok(())
}

fn supported_gpr(register: u8) -> bool {
    register < 31
}

#[cfg(test)]
mod tests {
    /// Register 31 in the 64-bit logical-immediate forms is the stack pointer.
    #[test]
    fn the_logical_immediate_form_accepts_the_stack_pointer() {
        // `and sp, x1, #0xf`: Rd is 31, the stack pointer.
        match crate::arm64::decode(0x9240_0c3f, 0) {
            Ok(Arm64Instruction::AndImmediate { rd, rn, .. }) => {
                assert_eq!(rd, 31, "Rd 31 is the stack pointer in this form");
                assert_eq!(rn, 1);
            }
            other => panic!("expected AndImmediate with Rd 31, got {other:?}"),
        }
        // `and x0, sp, #0xf`: Rn is 31.
        let word = (0x9240_0c20u32 & !(0x1f << 5)) | (31 << 5);
        match crate::arm64::decode(word, 0) {
            Ok(Arm64Instruction::AndImmediate { rd, rn, .. }) => {
                assert_eq!(rd, 0);
                assert_eq!(rn, 31, "Rn 31 is the stack pointer in this form");
            }
            other => panic!("expected AndImmediate with Rn 31, got {other:?}"),
        }
        // The real instruction that stopped the static image: `and sp, x0, #...`
        // at the sixth instruction of `_start`.
        assert!(
            crate::arm64::decode(0x927c_ec1f, 0).is_ok(),
            "the stack-alignment instruction a real _start uses must decode"
        );
    }

    #[test]
    fn the_unscaled_immediate_family_decodes_at_every_size_and_form() {
        // `ldurb w1, [x0, #-1]`, the word the real image holds at 0x25e2c0.
        assert_eq!(
            decode(0x385f_f001, 0).expect("ldurb decodes"),
            Arm64Instruction::LoadStoreIndexed {
                rt: 1,
                rn: 0,
                offset: -1,
                load: true,
                mode: AddressMode::Offset,
                width: 1,
                signed: false,
            }
        );
        // The same byte access as a store, and at halfword and word widths.
        assert_eq!(
            decode(0x381f_f001, 0).expect("sturb decodes"),
            Arm64Instruction::LoadStoreIndexed {
                rt: 1,
                rn: 0,
                offset: -1,
                load: false,
                mode: AddressMode::Offset,
                width: 1,
                signed: false,
            }
        );
        for (word, width) in [(0x785f_f001u32, 2u8), (0xb85f_f001, 4), (0xf85f_f001, 8)] {
            let decoded = decode(word, 0).expect("the width decodes");
            assert!(
                matches!(
                    decoded,
                    Arm64Instruction::LoadStoreIndexed {
                        width: w,
                        signed: false,
                        load: true,
                        ..
                    } if w == width
                ),
                "0x{word:08x} should be a {width}-byte unsigned load, got {decoded:?}"
            );
        }
        // The sign-extending loads, which the byte-at-a-time scan relies on.
        assert_eq!(
            decode(0x389f_f001, 0).expect("ldursb decodes"),
            Arm64Instruction::LoadStoreIndexed {
                rt: 1,
                rn: 0,
                offset: -1,
                load: true,
                mode: AddressMode::Offset,
                width: 1,
                signed: true,
            }
        );
        assert!(
            matches!(
                decode(0xb89f_f001, 0).expect("ldursw decodes"),
                Arm64Instruction::LoadStoreIndexed {
                    width: 4,
                    signed: true,
                    ..
                }
            ),
            "ldursw is a signed word load"
        );
        // Pre-index and post-index, which the same encoding carries.
        assert!(
            matches!(
                decode(0x3840_1401, 0).expect("post-index decodes"),
                Arm64Instruction::LoadStoreIndexed {
                    mode: AddressMode::PostIndex,
                    offset: 1,
                    ..
                }
            ),
            "post-index byte load"
        );
        assert!(
            matches!(
                decode(0x3840_1c01, 0).expect("pre-index decodes"),
                Arm64Instruction::LoadStoreIndexed {
                    mode: AddressMode::PreIndex,
                    offset: 1,
                    ..
                }
            ),
            "pre-index byte load"
        );
    }

    #[test]
    fn the_register_offset_forms_decode_with_and_without_post_index() {
        // `ldrb w1, [x0], x2` and its plain-offset twin `ldrb w1, [x0, x2]`:
        // the same fields, separated only by bits 11-10.
        let post = decode(0x3862_6401, 0).expect("post-index register offset decodes");
        assert_eq!(
            post,
            Arm64Instruction::LoadStoreRegisterOffset {
                rt: 1,
                rn: 0,
                rm: 2,
                width: 1,
                extend: IndexExtend::Lsl,
                scale: false,
                load: true,
                signed: false,
                narrow: false,
                post_index: true,
            }
        );
        let plain = decode(0x3862_6801, 0).expect("plain register offset decodes");
        assert!(
            matches!(
                plain,
                Arm64Instruction::LoadStoreRegisterOffset {
                    post_index: false,
                    ..
                }
            ),
            "the offset form must not write the base back"
        );
    }

    #[test]
    fn the_unscaled_family_still_refuses_what_it_does_not_implement() {
        // Bits 11-10 = 10 is the unprivileged LDTR/STTR family.
        assert!(
            decode(0x3840_1801, 0).is_err(),
            "unprivileged load must be refused"
        );
        // Size 3 with opc 2 or 3 is PRFM/PRFUM, not a load.
        assert!(decode(0xf89f_f000, 0).is_err(), "PRFM must be refused");
        assert!(decode(0xf89f_f800, 0).is_err(), "PRFUM must be refused");
    }

    #[test]
    fn the_vector_register_offset_forms_decode_the_index_and_its_shift() {
        // `STR (register, SIMD&FP)`, from the architecture's page: `size 111 V
        // 00 opc 1 Rm option S 10 Rn Rt`. The two words below are the ones the
        // milestone's second unnamed body holds.
        let cases = [
            // str s0, [x0, x3, lsl #2] - the shift is the access width, so it
            // scales the *index* by four.
            (
                0xbc23_7800u32,
                0u8,
                0u8,
                3u8,
                4u8,
                false,
                IndexExtend::Lsl,
                2u8,
            ),
            // str q0, [x0, x3] - no shift bit, so the index is used as it is.
            (0x3ca3_6800, 0, 0, 3, 16, false, IndexExtend::Lsl, 0),
            // str s0, [x0, xzr] - `Rm` 31 is `xzr`, a zero offset rather than a
            // register, and the decoder keeps it as the field value so the
            // backend can resolve it as zero.
            (0xbc3f_6800, 0, 0, 31, 4, false, IndexExtend::Lsl, 0),
        ];
        for (word, rt, rn, rm, width, load, extend, shift) in cases {
            assert_eq!(
                decode(word, 0).unwrap_or_else(|error| panic!("0x{word:08x}: {error}")),
                Arm64Instruction::VectorLoadStoreRegisterOffset {
                    rt,
                    rn,
                    rm,
                    width,
                    load,
                    extend,
                    shift,
                },
                "0x{word:08x}"
            );
        }
        // `option` 000 is unallocated: it must refuse rather than be read as
        // some extension of the index.
        assert!(matches!(
            decode(0xbc23_1800, 0),
            Err(TranslationError::UnsupportedInstruction { .. })
        ));
    }

    #[test]
    fn the_unscaled_vector_forms_decode_with_a_signed_byte_offset() {
        // `LDUR`/`STUR (SIMD&FP)`, read from the architecture's own pages: bits
        // 29..24 are 111100, `opc` selects store, load or the 128-bit form, and
        // the immediate is a signed nine-bit **byte** offset that is not scaled
        // by the width.
        //
        // The three words below are the ones the milestone's two unnamed bodies
        // actually hold, so this is the encoding those bodies need rather than a
        // synthetic example.
        let cases = [
            (
                0x3cdf_0081u32,
                1u8,
                4u8,
                -16i64,
                true,
                16u8,
                "ldur q1, [x4, #-0x10]",
            ),
            (0x3c9f_0080, 0, 4, -16, false, 16, "stur q0, [x4, #-0x10]"),
            (0xbc1f_c080, 0, 4, -4, false, 4, "stur s0, [x4, #-4]"),
            // A positive offset, to show the sign extension is not simply a
            // negative mask: `ldur q0, [x1, #0x10]`.
            (0x3cc1_0020, 0, 1, 16, true, 16, "ldur q0, [x1, #0x10]"),
        ];
        for (word, rt, rn, offset, load, width, name) in cases {
            let decoded = decode(word, 0).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(
                decoded,
                Arm64Instruction::VectorLoadStore {
                    rt,
                    rn,
                    offset,
                    load,
                    width,
                },
                "{name}"
            );
        }
        // The 128-bit form exists only at size 00, and the page's decode makes
        // `opc[1] == 1 && size != 00` UNDEF. `stur q0, [x1]` at size 10 is that
        // unallocated word, and it must refuse rather than be read as a
        // 128-bit store.
        assert!(matches!(
            decode(0xbcc0_0020, 0),
            Err(TranslationError::UnsupportedInstruction { .. })
        ));
    }

    #[test]
    fn the_vector_load_and_store_decode_at_every_width() {
        // `size` names the width and `opc` does not. opc 00 stores, 01 loads,
        // and 10 and 11 are the 128-bit store and load, allocated only at size
        // 00; size 00 is the byte, so 0x3d00_0020 is `str b0, [x1]` and
        // 0x3d80_0020 is `str q0, [x1]`.
        // This comment used to say the opposite - "size 00 with opc 00 is the
        // 32-bit S store" - and the table below agreed with it, which is why
        // every vector access in the engine had the wrong width for as long as
        // it did. The words and widths here are the encoding's, checked against
        // an independent disassembler.
        let cases: [(u32, u8, bool, i64, &str); 10] = [
            (0x3d00_0020, 1, false, 0, "str b0, [x1]"),
            (0x3d40_0020, 1, true, 0, "ldr b0, [x1]"),
            (0x7d00_0020, 2, false, 0, "str h0, [x1]"),
            (0x7d40_0020, 2, true, 0, "ldr h0, [x1]"),
            (0xbd00_0020, 4, false, 0, "str s0, [x1]"),
            (0xbd40_0020, 4, true, 0, "ldr s0, [x1]"),
            (0xfd00_0020, 8, false, 0, "str d0, [x1]"),
            (0xfd40_0020, 8, true, 0, "ldr d0, [x1]"),
            (0x3d80_0020, 16, false, 0, "str q0, [x1]"),
            (0x3dc0_0020, 16, true, 0, "ldr q0, [x1]"),
        ];
        for (word, width, load, offset, name) in cases {
            let decoded = decode(word, 0).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(
                decoded,
                Arm64Instruction::VectorLoadStore {
                    rt: 0,
                    rn: 1,
                    offset,
                    load,
                    width,
                },
                "{name}"
            );
        }
        // The offset scales with the access width: `ldr b0, [x1, #16]` has
        // imm12 = 16 and `ldr q0, [x1, #16]` has imm12 = 1.
        assert!(
            matches!(
                decode(0x3d40_4020, 0).expect("byte form decodes"),
                Arm64Instruction::VectorLoadStore {
                    offset: 16,
                    width: 1,
                    ..
                }
            ),
            "the byte form scales by one"
        );
        assert!(
            matches!(
                decode(0x3dc0_0420, 0).expect("vector form decodes"),
                Arm64Instruction::VectorLoadStore {
                    offset: 16,
                    width: 16,
                    ..
                }
            ),
            "the 128-bit form scales by sixteen"
        );
        // Size 10 with opc 10/11 and size 11 are unallocated: refused.
        assert!(decode(0xbd80_0020, 0).is_err());
        assert!(decode(0xfdc0_0020, 0).is_err());
    }

    #[test]
    fn the_three_same_group_decodes_the_operations_it_implements() {
        // `sqadd v0.16b, v1.16b, v1.16b`: Q=1, U=0, size=0, opcode 00001, bit 21
        // set, which is what puts it in this group rather than the copy one.
        assert_eq!(
            decode(0x4e21_0c20, 0).expect("sqadd decodes"),
            Arm64Instruction::VectorThreeSame {
                rd: 0,
                rn: 1,
                rm: 1,
                q: true,
                size: 1,
                op: VectorOperation::SignedSaturatingAdd,
            }
        );
        // 0x4e010c20, the word the image holds at 0x264b30, is NOT this group:
        // bit 21 is clear, and with Q=1, imm5=1 and 000011 in bits 15-10 it is
        // `dup v0.16b, w1` - the general-register broadcast a memset uses to
        // fill every lane. This assertion called it the element form for as
        // long as the decoder had one arm for both, so the two forms are pinned
        // side by side here: 0x4e010420 is the element form (`dup v0.16b,
        // v1.b[0]`, 000001 in bits 15-10) and reads a vector lane, and
        // 0x4e010020 is neither (000000 there is `tbl`) and must not decode.
        assert_eq!(
            decode(0x4e01_0c20, 0).expect("dup decodes"),
            Arm64Instruction::VectorDuplicateGeneral {
                rd: 0,
                rn: 1,
                q: true,
                size: 1,
            }
        );
        assert_eq!(
            decode(0x4e01_0420, 0).expect("dup element decodes"),
            Arm64Instruction::VectorDuplicate {
                rd: 0,
                rn: 1,
                q: true,
                size: 1,
                index: 0,
            }
        );
        assert!(matches!(
            decode(0x4e01_0020, 0),
            Err(TranslationError::UnsupportedInstruction { .. })
        ));
        assert!(matches!(
            decode(0x4e00_0c20, 0),
            Err(TranslationError::UnsupportedInstruction { .. })
        ));
        // The logical opcodes reuse the size field as part of the operation
        // selector: at size 00, U=0 is AND and U=1 is EOR. This assertion used
        // 0x4e21_1c20 - size 00, U=0 - and called it EOR, with a comment that
        // said the 0x4e top byte was EOR and the 0x6e one ORR. Both halves were
        // wrong: 0x4e21_1c20 is `and v0.16b, v1.16b, v1.16b` and the EOR is
        // 0x6e21_1c20. The test agreed with the decoder's table, so it guarded
        // the misreading instead of catching it.
        assert_eq!(
            decode(0x6e21_1c20, 0).expect("eor decodes"),
            Arm64Instruction::VectorThreeSame {
                rd: 0,
                rn: 1,
                rm: 1,
                q: true,
                size: 1,
                op: VectorOperation::Eor,
            }
        );
        // The same fields with U=0 are AND, and the size field carries the rest
        // of the logical group: 01 is BIC, 10 ORR, 11 ORN.
        // The size field is the operation selector here, so it is also the
        // element size the decoded instruction carries: 00 AND/EOR at one byte,
        // 01 BIC at two, 10 ORR at four.
        for (word, expected, size, name) in [
            (0x4e21_1c20u32, VectorOperation::And, 1u8, "and"),
            (0x4e61_1c20, VectorOperation::Bic, 2, "bic"),
            (0x4ea1_1c20, VectorOperation::Orr, 4, "orr"),
        ] {
            assert_eq!(
                decode(word, 0).expect("the logical form decodes"),
                Arm64Instruction::VectorThreeSame {
                    rd: 0,
                    rn: 1,
                    rm: 1,
                    q: true,
                    size,
                    op: expected,
                },
                "0x{word:08x} is {name}"
            );
        }
        // ORN is the fourth selector of the same group: `orn v0.16b, v1.16b,
        // v1.16b`. Its size field is the selector, so the decoded instruction
        // carries the byte width the lowering uses and not the field value.
        assert_eq!(
            decode(0x4ee1_1c20, 0).expect("orn decodes"),
            Arm64Instruction::VectorThreeSame {
                rd: 0,
                rn: 1,
                rm: 1,
                q: true,
                size: 8,
                op: VectorOperation::Orn,
            }
        );
        // CMHS is the unsigned compare at every size; the signed CMGE beside it
        // has no variant and refuses.
        assert_eq!(
            decode(0x6e21_3c20, 0).expect("cmhs decodes"),
            Arm64Instruction::VectorThreeSame {
                rd: 0,
                rn: 1,
                rm: 1,
                q: true,
                size: 1,
                op: VectorOperation::CompareGreaterEqualUnsigned,
            }
        );
        assert!(
            decode(0x4e21_3c20, 0).is_err(),
            "cmge signed is not modelled"
        );
        // The same group at halfword, word and doubleword element sizes.
        for (word, size) in [(0x4e61_0c20u32, 2u8), (0x4ea1_0c20, 4), (0x4ee1_0c20, 8)] {
            let decoded = decode(word, 0).expect("the size decodes");
            assert!(
                matches!(
                    decoded,
                    Arm64Instruction::VectorThreeSame { size: s, .. } if s == size
                ),
                "0x{word:08x} should decode at {size}-byte elements, got {decoded:?}"
            );
        }
    }

    #[test]
    fn the_shifted_register_add_sub_reads_rn_31_as_the_zero_register() {
        // 0xcb01_03e1 is `neg x1, x1`, which is `sub x1, xzr, x1`: in the
        // shifted-register variant a field of 31 is the zero register in every
        // position. The stack pointer is only reachable from the extended
        // variant, so 0xcb2363e1 - the same shape with bit 21 set - is the
        // `sub x1, sp, x3` this test used to claim 0xcb01_03e1 was.
        assert_eq!(
            decode(0xcb01_03e1, 0).expect("a shifted-register subtraction"),
            Arm64Instruction::Sub {
                rd: 1,
                rn: 31,
                rm: 1
            }
        );
        // With `S` set the same field is the zero register, not the stack
        // pointer. The encoding is `subs x1, xzr, x1`: a compare-and-store
        // against zero, and reading it as a stack-pointer read is what a
        // blanket "allow 31 in Rn" would have got wrong.
        assert_eq!(
            decode(0xeb01_03e1, 0).expect("a flag-setting shifted subtraction"),
            Arm64Instruction::Subs {
                rd: 1,
                rn: 31,
                rm: 1,
                shift: Shift::Lsl,
                amount: 0,
            },
            "with S set, Rn 31 is the zero register and not the stack pointer"
        );
    }

    #[test]
    fn the_data_cache_zero_decodes_with_any_register_in_rt() {
        // Rt is a free field, so the pattern has to leave bits 4..0 out of the
        // comparison. A mask that kept them would accept only Rt = 0 - which is
        // the word a single-word test would use, and the image's word has Rt = 3.
        for rt in [0u32, 3, 17, 31] {
            let word = 0xd50b_7420 | rt;
            assert_eq!(
                decode(word, 0).expect("a system instruction"),
                Arm64Instruction::DataCacheZero { rt: rt as u8 },
                "{word:#010x} with Rt = {rt}"
            );
        }
    }

    #[test]
    fn every_word_in_the_conditional_compare_class_decodes_to_the_compare_it_encodes() {
        // Every distinct word whose bits 31..21 are 01111010010 in the real
        // image - the class the run stops on at 0x264bc0. All 73 are the 32-bit
        // CCMN register form, and each field is compared against the bits that
        // encode it.
        const CLASS: [u32; 78] = [
            0x7a40d8c4u32,
            0x7a400a80u32,
            0x7a40d844u32,
            0x7a400800u32,
            0x7a400b40u32,
            0x7a40d864u32,
            0x7a421a82u32,
            0x7a480120u32,
            0x7a400820u32,
            0x7a400aa0u32,
            0x7a401264u32,
            0x7a40d904u32,
            0x7a40d924u32,
            0x7a4389c2u32,
            0x7a481140u32,
            0x7a492004u32,
            0x7a492160u32,
            0x7a4a1120u32,
            0x7a400804u32,
            0x7a400844u32,
            0x7a400881u32,
            0x7a4008c1u32,
            0x7a400940u32,
            0x7a400980u32,
            0x7a400b00u32,
            0x7a401800u32,
            0x7a4018a4u32,
            0x7a401900u32,
            0x7a401904u32,
            0x7a402820u32,
            0x7a402904u32,
            0x7a402944u32,
            0x7a403904u32,
            0x7a408020u32,
            0x7a40c920u32,
            0x7a40d804u32,
            0x7a40d884u32,
            0x7a40d8e4u32,
            0x7a40d944u32,
            0x7a411844u32,
            0x7a413040u32,
            0x7a420920u32,
            0x7a421902u32,
            0x7a429860u32,
            0x7a430a64u32,
            0x7a431924u32,
            0x7a431944u32,
            0x7a439924u32,
            0x7a439944u32,
            0x7a451080u32,
            0x7a46da64u32,
            0x7a481200u32,
            0x7a482024u32,
            0x7a483122u32,
            0x7a492140u32,
            0x7a492280u32,
            0x7a492284u32,
            0x7a493140u32,
            0x7a4a1160u32,
            0x7a4a2800u32,
            0x7a4a29e0u32,
            0x7a4a81a2u32,
            0x7a4b0140u32,
            0x7a4b2122u32,
            0x7a4c00a0u32,
            0x7a4c2162u32,
            0x7a4c3120u32,
            0x7a511240u32,
            0x7a521040u32,
            0x7a5328c0u32,
            0x7a580102u32,
            0x7a592920u32,
            0x7a5a2a20u32,
            // The five words the image's census found in `__mmap` and the
            // allocator. Every one is the immediate form, and the four with bit
            // 30 clear are `CCMN` - the operation this class used to refuse.
            0xba410804u32,
            0xba449902u32,
            0xba449b02u32,
            0xba410800u32,
            0xba411a84u32,
        ];
        for word in CLASS {
            let decoded =
                decode(word, 0).unwrap_or_else(|error| panic!("{word:#010x} refused: {error}"));
            let Arm64Instruction::ConditionalCompare {
                rn,
                rm,
                cond,
                nzcv,
                subtract,
                immediate,
                wide,
            } = decoded
            else {
                panic!("{word:#010x} decoded as {decoded:?}, not a conditional compare")
            };
            assert_eq!(u32::from(rn), (word >> 5) & 0x1f, "{word:#010x} Rn");
            assert_eq!(u32::from(rm), (word >> 16) & 0x1f, "{word:#010x} Rm");
            assert_eq!(
                cond,
                condition_code((word >> 12) & 0xf).expect("every code maps"),
                "{word:#010x} cond"
            );
            assert_eq!(u32::from(nzcv), word & 0xf, "{word:#010x} nzcv");
            assert_eq!(subtract, (word >> 30) & 1 == 1, "{word:#010x} op");
            assert_eq!(wide, (word >> 31) & 1 == 1, "{word:#010x} sf");
            // The immediate form is bits 11..10 = `10` and the register form
            // `00`. The opposite reading - testing bits 11..10 against `00` -
            // made every immediate word decode as a register one with the imm5
            // field read as `Rm`, which is the bug the image's own words found.
            assert_eq!(
                immediate,
                (word >> 10) & 0x3 == 0b10,
                "{word:#010x} register or immediate form"
            );
        }
    }

    #[test]
    fn every_word_in_the_vector_pair_class_decodes_to_the_pair_it_encodes() {
        // Every distinct word in the image whose bits 31..21 are 10101101000 -
        // the class the engine stops on at 0x264ba4, taken from the census of
        // the real 5.1 MB binary rather than from the one word that stopped the
        // run. Each must decode, and the fields must come back the way the word
        // encodes them, so a wrong bit position cannot pass on a single sample.
        const CLASS: [u32; 151] = [
            0xad000660u32,
            0xad0007e0u32,
            0xad0107e0u32,
            0xad000400u32,
            0xad000121u32,
            0xad000100u32,
            0xad000241u32,
            0xad0003e0u32,
            0xad000440u32,
            0xad000580u32,
            0xad0009a0u32,
            0xad000a60u32,
            0xad0103e0u32,
            0xad0203e0u32,
            0xad0283e0u32,
            0xad0303e0u32,
            0xad0383e0u32,
            0xad000101u32,
            0xad000162u32,
            0xad000460u32,
            0xad000520u32,
            0xad000640u32,
            0xad000923u32,
            0xad0183e0u32,
            0xad030be0u32,
            0xad0317e6u32,
            0xad000001u32,
            0xad000181u32,
            0xad0001c1u32,
            0xad0001e1u32,
            0xad000341u32,
            0xad0003e1u32,
            0xad000500u32,
            0xad000540u32,
            0xad0005c0u32,
            0xad000600u32,
            0xad0087e0u32,
            0xad010060u32,
            0xad010182u32,
            0xad0103e1u32,
            0xad010a60u32,
            0xad0186a0u32,
            0xad019ff0u32,
            0xad020981u32,
            0xad030181u32,
            0xad0483e0u32,
            0xad0807e0u32,
            0xad1807e0u32,
            0xad000041u32,
            0xad000120u32,
            0xad000201u32,
            0xad000221u32,
            0xad000222u32,
            0xad000280u32,
            0xad000321u32,
            0xad0004a0u32,
            0xad0004c0u32,
            0xad000542u32,
            0xad000620u32,
            0xad000960u32,
            0xad000a80u32,
            0xad0047f2u32,
            0xad006f3au32,
            0xad008be1u32,
            0xad010000u32,
            0xad010100u32,
            0xad010101u32,
            0xad010120u32,
            0xad010161u32,
            0xad0101c2u32,
            0xad010280u32,
            0xad010460u32,
            0xad0104a0u32,
            0xad0105e0u32,
            0xad010662u32,
            0xad010680u32,
            0xad010800u32,
            0xad010be3u32,
            0xad01773cu32,
            0xad018500u32,
            0xad0187e0u32,
            0xad018e60u32,
            0xad020100u32,
            0xad020120u32,
            0xad020261u32,
            0xad020280u32,
            0xad020281u32,
            0xad0203e2u32,
            0xad020660u32,
            0xad0207e0u32,
            0xad020920u32,
            0xad020961u32,
            0xad020be0u32,
            0xad020be1u32,
            0xad020fe1u32,
            0xad027f3eu32,
            0xad0283e1u32,
            0xad030100u32,
            0xad030161u32,
            0xad030263u32,
            0xad030280u32,
            0xad032728u32,
            0xad038340u32,
            0xad040261u32,
            0xad0402e0u32,
            0xad0403e0u32,
            0xad042f2au32,
            0xad0483e1u32,
            0xad050262u32,
            0xad0502e0u32,
            0xad05372cu32,
            0xad0583e1u32,
            0xad0602e0u32,
            0xad063f2eu32,
            0xad0683e1u32,
            0xad0702e0u32,
            0xad070321u32,
            0xad070be1u32,
            0xad0802e0u32,
            0xad0902e0u32,
            0xad0903e2u32,
            0xad0907e0u32,
            0xad0a02e0u32,
            0xad0a07e0u32,
            0xad0a83e1u32,
            0xad0b02e0u32,
            0xad0b07e0u32,
            0xad0c02e0u32,
            0xad0c0540u32,
            0xad0c07e0u32,
            0xad0c0fe0u32,
            0xad0d02e0u32,
            0xad0d07e0u32,
            0xad0e02e0u32,
            0xad0e07e0u32,
            0xad0f02e0u32,
            0xad0f07e0u32,
            0xad1007e0u32,
            0xad1107e0u32,
            0xad118700u32,
            0xad1207e0u32,
            0xad1387e0u32,
            0xad1487e0u32,
            0xad1507e0u32,
            0xad1587e0u32,
            0xad168be1u32,
            0xad1707e0u32,
            0xad1903e2u32,
            0xad1907e0u32,
            0xad190be1u32,
            0xad1a07e0u32,
        ];
        for word in CLASS {
            let decoded =
                decode(word, 0).unwrap_or_else(|error| panic!("{word:#010x} refused: {error}"));
            let Arm64Instruction::VectorLoadStorePair {
                rt,
                rt2,
                rn,
                offset,
                load,
                mode,
                width,
            } = decoded
            else {
                panic!("{word:#010x} decoded as {decoded:?}, not a vector pair")
            };
            assert_eq!(width, 16, "{word:#010x} is the 128-bit form");
            assert_eq!(u32::from(rt), word & 0x1f, "{word:#010x} Rt");
            assert_eq!(u32::from(rt2), (word >> 10) & 0x1f, "{word:#010x} Rt2");
            assert_eq!(u32::from(rn), (word >> 5) & 0x1f, "{word:#010x} Rn");
            assert_eq!(load, (word >> 22) & 1 == 1, "{word:#010x} L");
            let expected_mode = match (word >> 23) & 0x3 {
                0b00 | 0b10 => AddressMode::Offset,
                0b01 => AddressMode::PostIndex,
                _ => AddressMode::PreIndex,
            };
            assert_eq!(mode, expected_mode, "{word:#010x} mode");
            let raw = i64::from((word >> 15) & 0x7f);
            let signed = if raw & 0x40 != 0 { raw - 0x80 } else { raw };
            assert_eq!(offset, signed * 16, "{word:#010x} offset scaled by 16");
        }
    }

    #[test]
    fn the_three_same_operations_the_engine_does_not_implement_are_refused_by_name() {
        // Every opcode in the group that is not in the table must be a refusal,
        // not a no-op: a silently skipped vector operation corrupts a buffer
        // without any fault to trace.
        let mut refused = Vec::new();
        for u in 0..=1u32 {
            for opcode in 0..0x20u32 {
                let word = 0x0e20_0400 | (u << 29) | (opcode << 11) | (1 << 16) | 1;
                if decode(word, 0).is_err() {
                    refused.push((u, opcode));
                }
            }
        }
        // 64 encodings, of which the table implements a handful.
        assert!(
            refused.len() > 40,
            "the group should refuse most of its opcodes, refused {}",
            refused.len()
        );
        for (u, opcode) in &refused {
            let word = 0x0e20_0400 | (u << 29) | (opcode << 11) | (1 << 16) | 1;
            let error = decode(word, 0).expect_err("refused");
            assert!(
                matches!(error, TranslationError::UnsupportedInstruction { .. }),
                "0x{word:08x} (u={u}, opcode={opcode:05b}) must be refused by name, got {error:?}"
            );
        }
    }

    #[test]
    fn the_byte_address_forms_decode_with_their_signed_immediate() {
        // `adr x3, #-120`, the word the real image holds at 0x25e464.
        assert_eq!(
            decode(0x10ff_fc43, 0).expect("adr decodes"),
            Arm64Instruction::Adr {
                rd: 3,
                immediate: -120
            }
        );
        // `adr x0, #8` and `adr x0, #-8`: the two directions of the field.
        assert_eq!(
            decode(0x1000_0040, 0).expect("adr decodes"),
            Arm64Instruction::Adr {
                rd: 0,
                immediate: 8
            }
        );
        assert_eq!(
            decode(0x10ff_ffc0, 0).expect("adr decodes"),
            Arm64Instruction::Adr {
                rd: 0,
                immediate: -8
            }
        );
        // The page form keeps its own meaning: `adrp x0, #-4096`.
        assert_eq!(
            decode(0xf0ff_ffe0, 0).expect("adrp decodes"),
            Arm64Instruction::Adrp {
                rd: 0,
                immediate: -4096
            }
        );
    }

    #[test]
    fn the_byte_address_forms_write_the_zero_register_and_discard_the_result() {
        // Rd = 31 in ADR and ADRP is the zero register, not the stack pointer:
        // neither form has an SP encoding, so the destination is discarded and
        // the word is legal. Capstone reads 0x10fffc5f as `adr xzr, #-120` and
        // 0xf0ffffdf as `adrp xzr, ...`, which is the same reading. This test
        // used to assert the opposite, and the reason it gave - "Rd = 31 is SP"
        // - is the misreading that made the decoder refuse every form with a 31
        // in it.
        for word in [0x10ff_fc5f, 0xf0ff_ffdf] {
            match decode(word, 0) {
                Ok(Arm64Instruction::Adr { rd: 31, .. })
                | Ok(Arm64Instruction::Adrp { rd: 31, .. }) => {}
                other => panic!("0x{word:08x} should decode with Rd = 31, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_extended_register_add_decodes_with_its_fields() {
        // The word a real static image carries at 0x25e440: bit 21 set makes it
        // the extended-register form, `add x2, x2, w1, sxtw #3`.
        match crate::arm64::decode(0x8b21_cc42, 0) {
            Ok(Arm64Instruction::ExtendedArithmetic {
                rd,
                rn,
                rm,
                option,
                amount,
                subtract,
                set_flags,
                wide,
            }) => {
                assert_eq!((rd, rn, rm), (2, 2, 1), "the registers the encoding names");
                assert_eq!(option, Extend::Sxtw, "the option field is sxtw");
                assert_eq!(amount, 3, "the imm3 shift");
                assert!(!subtract, "op clear is the add");
                assert!(!set_flags, "S clear");
                assert!(wide, "sf set is the 64-bit form");
            }
            other => panic!("expected ExtendedArithmetic, got {other:?}"),
        }
        // The same word with op set is the subtract.
        match crate::arm64::decode(0xcb21_cc42, 0) {
            Ok(Arm64Instruction::ExtendedArithmetic {
                option,
                amount,
                subtract,
                ..
            }) => {
                assert_eq!(option, Extend::Sxtw);
                assert_eq!(amount, 3);
                assert!(subtract, "op set is the subtract");
            }
            other => panic!("expected ExtendedArithmetic, got {other:?}"),
        }
    }

    #[test]
    fn the_extended_register_family_decodes_both_widths_and_both_operations() {
        // imm3 above 4 is not an encoding the architecture defines.
        let imm3_five = (0x8b21_cc42u32 & !(0b111 << 10)) | (5 << 10);
        assert!(
            crate::arm64::decode(imm3_five, 0).is_err(),
            "imm3 of 5 is undefined"
        );
        // This test used to assert that the 32-bit form and the flag-setting
        // form were refused, on the premise that only the 64-bit unflagged form
        // was in the subset. Both are in it now: the image needs
        // `subs xzr, x2, w0, sxtw`, and a family with three of its four shapes
        // refused is a family that stops a run every time it is met.
        match crate::arm64::decode(0x0b21_cc42, 0) {
            Ok(Arm64Instruction::ExtendedArithmetic {
                wide, set_flags, ..
            }) => {
                assert!(!wide, "sf clear is the 32-bit form");
                assert!(!set_flags, "S clear");
            }
            other => panic!("expected ExtendedArithmetic, got {other:?}"),
        }
        match crate::arm64::decode(0xab21_cc42, 0) {
            Ok(Arm64Instruction::ExtendedArithmetic {
                set_flags,
                subtract,
                wide,
                ..
            }) => {
                assert!(set_flags, "S set is the flag-setting form");
                assert!(!subtract, "op clear is the add");
                assert!(wide, "sf set");
            }
            other => panic!("expected ExtendedArithmetic, got {other:?}"),
        }
        // The image's word: `subs xzr, x2, w0, sxtw`, a compare against a
        // sign-extended word.
        match crate::arm64::decode(0xeb20_c05f, 0) {
            Ok(Arm64Instruction::ExtendedArithmetic {
                rd,
                rn,
                rm,
                option,
                amount,
                subtract,
                set_flags,
                wide,
            }) => {
                assert_eq!((rd, rn, rm), (31, 2, 0), "Rd, Rn, Rm");
                assert_eq!(option, Extend::Sxtw, "option 110 is sxtw");
                assert_eq!(amount, 0, "imm3");
                assert!(subtract && set_flags && wide, "subs x, 64-bit");
            }
            other => panic!("expected ExtendedArithmetic, got {other:?}"),
        }
    }

    #[test]
    fn the_simd_and_fp_load_store_forms_do_not_decode_as_integer_ones() {
        // Bit 26 is `V`, and the integer load/store arms share every other field
        // with the SIMD and FP ones. Without it in their masks a vector store
        // decoded as an integer load: 0x3c8bc0b4 is `stur q20, [x5, #0xbc]`, a
        // 128-bit store, and it came out as a one-byte signed load with the
        // store's bit read as a load. A wrong value is a bug; a wrong class is a
        // wrong program, so these are refused until the vector form is modelled.
        // `stur q20, [x5, #0xbc]` has left this list for the same reason
        // `ldr q4, [x0, #0x40]!` left it: the unscaled vector form is modelled
        // now, which is the condition the sentence above sets - "refused until
        // the vector form is modelled". It is asserted as the store it is, at
        // the width and with the signed byte offset the encoding names.
        assert_eq!(
            decode(0x3c8b_c0b4, 0).expect("stur decodes"),
            Arm64Instruction::VectorLoadStore {
                rt: 20,
                rn: 5,
                offset: 0xbc,
                load: false,
                width: 16,
            }
        );
        // `str q8, [x7, w27, sxtw]` has not moved: the vector register-offset
        // form is still unmodelled, and its refusal is still true.
        // `str q8, [x7, w27, sxtw]` was the last word in that list, and the
        // register-offset form is modelled now, so it has left it too. What the
        // test was built to prevent is asserted directly: the word decodes as
        // the vector store it is, with `sxtw` as its extension, and never as an
        // integer access.
        assert_eq!(
            decode(0x3cbb_c8e8, 0).expect("str q8, [x7, w27, sxtw] decodes"),
            Arm64Instruction::VectorLoadStoreRegisterOffset {
                rt: 8,
                rn: 7,
                rm: 27,
                width: 16,
                load: false,
                extend: IndexExtend::Sxtw,
                shift: 0,
            }
        );
        // `ldr q4, [x0, #0x40]!` has left that list because the vector form is
        // now modelled, which is the condition the comment above set: "refused
        // until the vector form is modelled". It still must not decode as an
        // integer access, which is what this test is named for - so it is
        // asserted as the vector load it is, at the width and with the writeback
        // the encoding names. The other two words above did not move: `stur` and
        // the `sxtw` register-offset form are still unmodelled, and their
        // refusal is still true.
        assert!(
            matches!(
                decode(0x3cc4_0c04, 0),
                Ok(Arm64Instruction::VectorWriteback {
                    rt: 4,
                    rn: 0,
                    offset: 0x40,
                    store: false,
                    post: false,
                })
            ),
            "ldr q4, [x0, #0x40]! is a 128-bit pre-index load, not an integer access"
        );
        // The integer forms either side of them still decode, which is what says
        // the guard is the V bit and not the whole family.
        assert!(
            matches!(
                decode(0x389b_648c, 0),
                Ok(Arm64Instruction::LoadStoreIndexed {
                    width: 1,
                    signed: true,
                    ..
                })
            ),
            "ldrsb x12, [x4], #-74 is an integer signed byte load"
        );
        assert!(
            matches!(decode(0xf940_0400, 0), Ok(Arm64Instruction::Load { .. })),
            "ldr x0, [x0] is an integer load"
        );
    }

    #[test]
    fn the_compare_and_swap_family_decodes_its_ordering_bits_and_refuses_the_gap() {
        // CAS, CASA, CASL and CASAL differ only in the ordering bits, and at one
        // thread all four compare and swap the same way. CASL used to be refused
        // here on the belief that release without acquire was unallocated;
        // capstone 5.0.7 reads its word, so the word is decoded now.
        for (word, name) in [
            (0x88a0_7c41u32, "cas w0, w1, [x2]"),
            (0x88e0_7c41, "casa w0, w1, [x2]"),
            (0xc8e0_7c41, "casa x0, x1, [x2]"),
            (0x88a0_fc41, "casl w0, w1, [x2]"),
            (0xc8a0_fc41, "casl x0, x1, [x2]"),
            (0x88e0_7c61, "casal w0, w1, [x2]"),
        ] {
            match crate::arm64::decode(word, 0) {
                Ok(Arm64Instruction::CompareAndSwap { .. }) => {}
                other => panic!("{name} ({word:#x}) should decode, got {other:?}"),
            }
        }
        // The word this arm does not take is the one with bit 21 clear, which is
        // the pair group rather than the single compare-and-swap: 0x88c07c41 has
        // bit 23 set and bit 21 clear, the decoder refuses it, and so does
        // capstone. It was labelled CASL here, which was wrong - CASL sets `o0`
        // and keeps bit 21, and 0x88a0fc41 is its word.
        assert!(
            crate::arm64::decode(0x88c0_7c41, 0).is_err(),
            "0x88c07c41 is in the pair group (bit 21 clear), which this decoder \
             does not implement"
        );
    }

    #[test]
    fn ands_decodes_with_the_zero_register_and_the_32_bit_forms_do_too() {
        // ANDS was outside the subset until the image needed `tst`; it decodes
        // now, in both widths, and in both a field of 31 is the zero register
        // rather than SP - which is what makes it different from the 64-bit
        // AND/ORR/EOR immediates that share the encoding.
        match crate::arm64::decode(0x7200_0c3f, 0) {
            Ok(Arm64Instruction::AndsImmediate { rd, rn, wide, .. }) => {
                assert_eq!((rd, rn, wide), (31, 1, false));
            }
            other => panic!("expected AndsImmediate, got {other:?}"),
        }
        match crate::arm64::decode(0xf27e_001f, 0) {
            Ok(Arm64Instruction::AndsImmediate {
                rd,
                rn,
                wide,
                immediate,
            }) => {
                assert_eq!((rd, rn, wide, immediate), (31, 0, true, 4));
            }
            other => panic!("expected AndsImmediate, got {other:?}"),
        }
        // The 32-bit form reads 31 as the zero register, which it already did.
        match crate::arm64::decode(0x1200_0c3f, 0) {
            Ok(Arm64Instruction::AndImmediate32 { rd, .. }) => assert_eq!(rd, 31),
            other => panic!("expected AndImmediate32, got {other:?}"),
        }
    }

    use super::*;

    #[test]
    fn decodes_branch_through_a_register() {
        // BR Xn is 0xd61f0020 | Rn << 5 and BLR Xn is 0xd63f0020 | Rn << 5. Both
        // carry the register the branch goes through, which is the whole of what
        // the instruction says.
        assert_eq!(
            decode(0xd61f_0020, 0),
            Ok(Arm64Instruction::BranchRegister { rn: 1 })
        );
        assert_eq!(
            decode(0xd63f_0020, 0),
            Ok(Arm64Instruction::BranchLinkRegister { rn: 1 })
        );
        assert_eq!(
            decode(0xd61f_01e0, 4),
            Ok(Arm64Instruction::BranchRegister { rn: 15 })
        );
    }

    #[test]
    fn decodes_ret_through_another_register_as_the_branch_it_is() {
        // `RET Xn` for any register but X30 is `BR Xn` in the architecture, and this
        // decoder used to refuse it, which stopped the reference interpreter from
        // running `busybox stat /` at all: the image reaches one at code offset 4 of a
        // body it enters. X30 keeps the return the executor knows, because that is the
        // one that ends a body.
        assert_eq!(
            decode(0xd65f_01e0, 4),
            Ok(Arm64Instruction::BranchRegister { rn: 15 })
        );
        assert_eq!(
            decode(0xd65f_0020, 0),
            Ok(Arm64Instruction::BranchRegister { rn: 1 })
        );
        assert_eq!(
            decode(0xd65f_03c0, 0),
            Ok(Arm64Instruction::Return),
            "RET X30 is still the return, not a branch"
        );
    }

    #[test]
    fn compare_immediate_decodes_both_flag_setting_encodings() {
        // Real compiler output uses both: CMP as SUBS with the zero register,
        // and CMP as ADDS with the zero register. The operation has to survive
        // decoding because the two set carry differently.
        assert!(matches!(
            decode(0x3100_041f, 0).unwrap(),
            Arm64Instruction::CompareImmediate32 {
                rn: 0,
                immediate: 1,
                operation: CompareOperation::Add
            }
        ));
        assert!(matches!(
            decode(0x7100_041f, 0).unwrap(),
            Arm64Instruction::CompareImmediate32 {
                rn: 0,
                immediate: 1,
                operation: CompareOperation::Subtract
            }
        ));
        assert!(matches!(
            decode(0xb100_041f, 0).unwrap(),
            Arm64Instruction::CompareImmediate {
                rn: 0,
                immediate: 1,
                operation: CompareOperation::Add
            }
        ));
        assert!(matches!(
            decode(0xf100_041f, 0).unwrap(),
            Arm64Instruction::CompareImmediate {
                rn: 0,
                immediate: 1,
                operation: CompareOperation::Subtract
            }
        ));
    }

    #[test]
    fn decodes_the_supported_subset() {
        assert_eq!(
            decode(0x8b01_0000, 0),
            Ok(Arm64Instruction::Add {
                rd: 0,
                rn: 0,
                rm: 1,
            })
        );
        assert_eq!(
            decode(0xcb02_0003, 4),
            Ok(Arm64Instruction::Sub {
                rd: 3,
                rn: 0,
                rm: 2,
            })
        );
        assert_eq!(
            decode(0xaa01_03e0, 8),
            Ok(Arm64Instruction::MovRegister { rd: 0, rm: 1 })
        );
        assert_eq!(
            decode(0xd280_0540, 12),
            Ok(Arm64Instruction::MovImmediate {
                rd: 0,
                immediate: 42
            })
        );
        assert_eq!(decode(0xd65f_03c0, 16), Ok(Arm64Instruction::Return));
        assert_eq!(
            decode(0x3618_0040, 20),
            Ok(Arm64Instruction::TestBitBranch {
                rt: 0,
                bit: 3,
                nonzero: false,
                displacement: 8,
            })
        );
        assert_eq!(
            decode(0xb7f8_0040, 24),
            Ok(Arm64Instruction::TestBitBranch {
                rt: 0,
                bit: 63,
                nonzero: true,
                displacement: 8,
            })
        );
    }

    #[test]
    fn decodes_mov_not_immediate() {
        // mov w1, #-116 is MOVN w1, #0x73
        assert_eq!(
            decode(0x1280_0e61, 0),
            Ok(Arm64Instruction::MovImmediate32 {
                rd: 1,
                immediate: 0xffff_ff8c,
            })
        );
        // movn x1, #0x73
        assert_eq!(
            decode(0x9280_0e61, 4),
            Ok(Arm64Instruction::MovImmediate {
                rd: 1,
                immediate: 0xffff_ffff_ffff_ff8c,
            })
        );
        // movn x2, #0x1, lsl #16
        assert_eq!(
            decode(0x92a0_0022, 8),
            Ok(Arm64Instruction::MovImmediate {
                rd: 2,
                immediate: 0xffff_ffff_fffe_ffff,
            })
        );
    }

    #[test]
    fn decodes_flag_setting_add_and_sub_immediate_32() {
        // adds w2, w0, #1
        assert_eq!(
            decode(0x3100_0402, 0),
            Ok(Arm64Instruction::AddsImmediate32 {
                rd: 2,
                rn: 0,
                immediate: 1,
            })
        );
        // subs w2, w0, #1
        assert_eq!(
            decode(0x7100_0402, 4),
            Ok(Arm64Instruction::SubsImmediate32 {
                rd: 2,
                rn: 0,
                immediate: 1,
            })
        );
        // adds w2, w0, #0x1000, lsl #12
        assert_eq!(
            decode(0x3140_0402, 8),
            Ok(Arm64Instruction::AddsImmediate32 {
                rd: 2,
                rn: 0,
                immediate: 0x1000,
            })
        );
        // subs w2, w0, #0xff
        assert_eq!(
            decode(0x7103_fc02, 12),
            Ok(Arm64Instruction::SubsImmediate32 {
                rd: 2,
                rn: 0,
                immediate: 0xff,
            })
        );
    }

    #[test]
    fn decodes_logical_immediate() {
        // and w0, w0, #0xf000
        assert_eq!(
            decode(0x1214_0c00, 0),
            Ok(Arm64Instruction::AndImmediate32 {
                rd: 0,
                rn: 0,
                immediate: 0xf000,
            })
        );
        // and x2, x0, #0xff
        assert_eq!(
            decode(0x9240_1c02, 4),
            Ok(Arm64Instruction::AndImmediate {
                rd: 2,
                rn: 0,
                immediate: 0xff,
            })
        );
        // orr x2, x0, #1
        assert_eq!(
            decode(0xb240_0002, 8),
            Ok(Arm64Instruction::OrrImmediate {
                rd: 2,
                rn: 0,
                immediate: 1,
            })
        );
        // eor x2, x0, #0xffff
        assert_eq!(
            decode(0xd240_3c02, 12),
            Ok(Arm64Instruction::EorImmediate {
                rd: 2,
                rn: 0,
                immediate: 0xffff,
            })
        );
        // orr w1, w1, #1
        assert_eq!(
            decode(0x3200_0021, 16),
            Ok(Arm64Instruction::OrrImmediate32 {
                rd: 1,
                rn: 1,
                immediate: 1,
            })
        );
        // N = 0 with an all-ones imms field is a reserved encoding.
        assert_eq!(
            decode(0x9200_fc00, 20),
            Err(TranslationError::UnsupportedInstruction {
                word: 0x9200_fc00,
                offset: 20,
            })
        );
    }

    #[test]
    fn decodes_flag_setting_add_and_sub() {
        assert_eq!(
            decode(0xeb01_0002, 0),
            Ok(Arm64Instruction::Subs {
                rd: 2,
                rn: 0,
                rm: 1,
                shift: Shift::Lsl,
                amount: 0,
            })
        );
        assert_eq!(
            decode(0xab01_0802, 4),
            Ok(Arm64Instruction::Adds {
                rd: 2,
                rn: 0,
                rm: 1,
                shift: Shift::Lsl,
                amount: 2,
            })
        );
        assert_eq!(
            decode(0xeb81_1002, 8),
            Ok(Arm64Instruction::Subs {
                rd: 2,
                rn: 0,
                rm: 1,
                shift: Shift::Asr,
                amount: 4,
            })
        );
    }

    #[test]
    fn decodes_flag_setting_immediate_add_and_sub() {
        assert_eq!(
            decode(0xf1000408, 0),
            Ok(Arm64Instruction::SubsImmediate {
                rd: 8,
                rn: 0,
                immediate: 1,
            })
        );
        assert_eq!(
            decode(0xb1000822, 0),
            Ok(Arm64Instruction::AddsImmediate {
                rd: 2,
                rn: 1,
                immediate: 2,
            })
        );
        assert_eq!(
            decode(0xb1400422, 0),
            Ok(Arm64Instruction::AddsImmediate {
                rd: 2,
                rn: 1,
                immediate: 4096,
            })
        );
    }

    #[test]
    fn decodes_multiply_add_and_subtract_with_their_aliases() {
        // mul x10, x8, x9: the MADD alias with the zero register as addend.
        assert_eq!(
            decode(0x9b097d0a, 0),
            Ok(Arm64Instruction::MultiplyAdd {
                rd: 10,
                rn: 8,
                rm: 9,
                ra: 31,
            })
        );
        // mul w0, w1, w0: the 32-bit alias.
        assert_eq!(
            decode(0x1b007c20, 0),
            Ok(Arm64Instruction::MultiplyAdd32 {
                rd: 0,
                rn: 1,
                rm: 0,
                ra: 31,
            })
        );
        // madd x2, x3, x4, x5: a real addend, which is not the alias.
        assert_eq!(
            decode(0x9b041462, 0),
            Ok(Arm64Instruction::MultiplyAdd {
                rd: 2,
                rn: 3,
                rm: 4,
                ra: 5,
            })
        );
        // madd w2, w3, w4, w5
        assert_eq!(
            decode(0x1b041462, 0),
            Ok(Arm64Instruction::MultiplyAdd32 {
                rd: 2,
                rn: 3,
                rm: 4,
                ra: 5,
            })
        );
        // msub x6, x7, x8, x9
        assert_eq!(
            decode(0x9b08a4e6, 0),
            Ok(Arm64Instruction::MultiplySub {
                rd: 6,
                rn: 7,
                rm: 8,
                ra: 9,
            })
        );
        // mneg x2, x3, x4: MSUB with the zero register as subtrahend base.
        assert_eq!(
            decode(0x9b04fc62, 0),
            Ok(Arm64Instruction::MultiplySub {
                rd: 2,
                rn: 3,
                rm: 4,
                ra: 31,
            })
        );
    }

    #[test]
    fn decodes_both_high_multiplies() {
        // umulh x8, x8, x9
        assert_eq!(
            decode(0x9bc97d08, 0),
            Ok(Arm64Instruction::MultiplyHighUnsigned {
                rd: 8,
                rn: 8,
                rm: 9,
            })
        );
        // smulh x8, x8, x9: the same row of the table with `op31` 0b010. It was
        // refused until a real program needed it - `busybox ls -l` reaches it at
        // 0x488460 - and the sign is the whole difference from the form above.
        assert_eq!(
            decode(0x9b497d08, 0),
            Ok(Arm64Instruction::MultiplyHighSigned {
                rd: 8,
                rn: 8,
                rm: 9,
            })
        );
    }

    #[test]
    fn decodes_extract_and_its_rotate_alias() {
        // extr x8, x8, x10, #1
        assert_eq!(
            decode(0x93ca0508, 0),
            Ok(Arm64Instruction::Extract {
                rd: 8,
                rn: 8,
                rm: 10,
                lsb: 1,
            })
        );
        // ror x3, x3, #4 is EXTR with the same register in both halves.
        assert_eq!(
            decode(0x93c31063, 0),
            Ok(Arm64Instruction::Extract {
                rd: 3,
                rn: 3,
                rm: 3,
                lsb: 4,
            })
        );
        // extr w0, w1, w2, #4
        assert_eq!(
            decode(0x13821020, 0),
            Ok(Arm64Instruction::Extract32 {
                rd: 0,
                rn: 1,
                rm: 2,
                lsb: 4,
            })
        );
    }

    #[test]
    fn decodes_the_clear_alias() {
        // mov x0, xzr is ORR X0, XZR, XZR, the canonical clear: a compiler
        // emits it to return zero, so a decoder that refuses it fails every
        // zero-returning function at once instead of looking wrong on one
        // instruction.
        assert_eq!(
            decode(0xaa1f03e0, 0),
            Ok(Arm64Instruction::MovZero { rd: 0 })
        );
    }

    #[test]
    fn decodes_32_bit_wide_moves() {
        assert_eq!(
            decode(0x5280_0003, 0),
            Ok(Arm64Instruction::MovImmediate32 {
                rd: 3,
                immediate: 0
            })
        );
        assert_eq!(
            decode(0x5280_0044, 0),
            Ok(Arm64Instruction::MovImmediate32 {
                rd: 4,
                immediate: 2
            })
        );
        assert_eq!(
            decode(0x72a2_4681, 0),
            Ok(Arm64Instruction::MovKeep32 {
                rd: 1,
                immediate: 0x1234,
                shift: 16,
            })
        );
    }

    #[test]
    fn decodes_the_hint_space() {
        assert_eq!(
            decode(0xd503_201f, 0),
            Ok(Arm64Instruction::Hint { immediate: 0 })
        );
        // `bti c` and `paciasp`: NOPs when the feature is absent, which is the
        // state this engine models, so they decode as hints rather than being
        // refused.
        assert_eq!(
            decode(0xd503_245f, 0),
            Ok(Arm64Instruction::Hint { immediate: 34 })
        );
        assert_eq!(
            decode(0xd503_233f, 0),
            Ok(Arm64Instruction::Hint { immediate: 25 })
        );
    }

    #[test]
    fn decodes_the_barriers_and_refuses_the_rest_of_the_group() {
        assert_eq!(
            decode(0xd503_3bbf, 0),
            Ok(Arm64Instruction::Barrier {
                kind: BarrierKind::Dmb
            })
        );
        assert_eq!(
            decode(0xd503_3f9f, 0),
            Ok(Arm64Instruction::Barrier {
                kind: BarrierKind::Dsb
            })
        );
        assert_eq!(
            decode(0xd503_3fdf, 0),
            Ok(Arm64Instruction::Barrier {
                kind: BarrierKind::Isb
            })
        );
        // `clrex` shares the group and is not a barrier: it clears the
        // exclusive monitor, which this engine models, so treating it as an
        // ordering hint would leave a monitor held that the guest released.
        assert!(matches!(
            decode(0xd503_305f, 0),
            Err(TranslationError::UnsupportedInstruction { .. })
        ));
    }

    #[test]
    fn decodes_every_condition_code() {
        let expected = [
            Condition::Eq,
            Condition::Ne,
            Condition::Cs,
            Condition::Cc,
            Condition::Mi,
            Condition::Pl,
            Condition::Vs,
            Condition::Vc,
            Condition::Hi,
            Condition::Ls,
            Condition::Ge,
            Condition::Lt,
            Condition::Gt,
            Condition::Le,
            Condition::Al,
            Condition::Al,
        ];
        for (code, condition) in expected.into_iter().enumerate() {
            assert_eq!(
                decode(0x5400_0040 | code as u32, 0),
                Ok(Arm64Instruction::BranchCondition {
                    condition,
                    displacement: 8,
                })
            );
        }
    }

    #[test]
    fn rejects_instructions_outside_the_subset() {
        // An SVE word (0x04e0e3e0, from libunwind's ZA code). The refusal
        // fixture names an instruction the engine will never support: it targets
        // baseline AArch64, so SVE and SME stay outside the subset permanently.
        // The word here used to be `SDIV`, which the engine has since learned.
        // Memory tagging is the same kind of boundary. `ldg` and `stzg` need a
        // model of where allocation tags live and whether the top byte of an
        // address is honoured, and the engine has answered neither: they are
        // out of the subset by decision, not by omission. When a real program
        // needs them, that is when the model gets designed.
        assert!(
            decode(0xd960_0000, 0).is_err(),
            "LDG must be refused: memory tagging is outside the subset"
        );
        assert!(
            decode(0xd960_0800, 0).is_err(),
            "STZG must be refused: memory tagging is outside the subset"
        );
        assert_eq!(
            decode(0x04e0_e3e0, 0),
            Err(TranslationError::UnsupportedInstruction {
                word: 0x04e0_e3e0,
                offset: 0
            })
        );
        // RET X1 used to be listed here as a refusal. It is not one: it is `BR X1` in
        // the architecture, and refusing it stopped the reference interpreter from
        // running `busybox stat /` at all. The assertion moved to
        // `decodes_ret_through_another_register_as_the_branch_it_is`, which is where a
        // reader looking for how RET Xn decodes will look; deleting it here without
        // saying where it went would be the quiet kind of removal.
    }

    #[test]
    fn decodes_read_system_register() {
        // mrs x1, TPIDR_EL0
        assert_eq!(
            decode(0xd53b_d041, 0),
            Ok(Arm64Instruction::ReadSystemRegister {
                rd: 1,
                register: SystemRegister::ThreadPointerEl0,
            })
        );
        // mrs x2, FPCR
        assert_eq!(
            decode(0xd53b_4402, 4),
            Ok(Arm64Instruction::ReadSystemRegister {
                rd: 2,
                register: SystemRegister::FloatingPointControl,
            })
        );
        // mrs x3, CTR_EL0
        assert_eq!(
            decode(0xd53b_0023, 8),
            Ok(Arm64Instruction::ReadSystemRegister {
                rd: 3,
                register: SystemRegister::CacheTypeEl0,
            })
        );
        // mrs x4, DCZID_EL0
        assert_eq!(
            decode(0xd53b_00e4, 12),
            Ok(Arm64Instruction::ReadSystemRegister {
                rd: 4,
                register: SystemRegister::DataCacheZeroIdEl0,
            })
        );
        // mrs x5, TPIDR2_EL0
        assert_eq!(
            decode(0xd53b_d0a5, 16),
            Ok(Arm64Instruction::ReadSystemRegister {
                rd: 5,
                register: SystemRegister::ThreadPointer2El0,
            })
        );
        // mrs x6, FPSR
        assert_eq!(
            decode(0xd53b_4426, 20),
            Ok(Arm64Instruction::ReadSystemRegister {
                rd: 6,
                register: SystemRegister::FloatingPointStatus,
            })
        );
        // mrs x0, S3_3_C2_C5_1 (debug breakpoint value register) has no
        // architectural value, so it stays unsupported rather than guessed.
        assert_eq!(
            decode(0xd53b_2520, 24),
            Err(TranslationError::UnsupportedInstruction {
                word: 0xd53b_2520,
                offset: 24
            })
        );
        // mrs x0, S3_3_C10_C2_4 is implementation-defined for the same reason.
        assert_eq!(
            decode(0xd53b_a280, 28),
            Err(TranslationError::UnsupportedInstruction {
                word: 0xd53b_a280,
                offset: 28
            })
        );
    }

    #[test]
    fn a_field_of_31_is_the_zero_register_rather_than_an_error() {
        // `add xzr, x0, x1`: the sum is discarded and the operands are read.
        // This test used to assert the word was refused, on the premise that a
        // zero-register destination was outside the subset; the image's own
        // `subs xzr, xzr, x3, lsr #32` is the case that made the premise wrong.
        assert_eq!(
            decode(0x8b01_001f, 0),
            Ok(Arm64Instruction::Add {
                rd: 31,
                rn: 0,
                rm: 1
            })
        );
    }
}
