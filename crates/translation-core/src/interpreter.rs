//! Safe, bounded interpreter for the reference ARM64 instruction subset.

use crate::arm64::{
    AddressMode, Arm64Instruction as I, CompareOperation, Condition, FpArithmeticOperation,
    FpMoveForm, OneSourceOperation, SelectOp, Shift, decode,
};
use crate::{GuestMemory, TranslationError};

/// Hard ceiling applied even if a caller supplies a larger execution budget.
pub const MAX_EXECUTION_STEPS: usize = 1_000_000;

/// Decoded ARM64 instructions with statically validated in-function branches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceInterpreter {
    instructions: Vec<I>,
    /// The raw words, parallel to `instructions`, so a refusal can name the
    /// word it stopped on rather than a placeholder.
    words: Vec<u32>,
    guest_address: u64,
    /// For a unit: one `(first instruction index, base address)` per body, in
    /// the order the bodies were given. `None` for a single body, whose
    /// addresses are body-relative offsets.
    unit_bodies: Option<Vec<(usize, u64)>>,
    /// For a unit: every address a `ret` may legally return to, which is the
    /// instruction after each call. Sorted.
    unit_return_addresses: Option<Vec<u64>>,
}

/// Backwards-compatible alias for [`ReferenceInterpreter`].
pub type ExecutionPlan = ReferenceInterpreter;

pub use crate::state::{GuestState, Nzcv};

/// How a reference execution stopped.
///
/// A single-step loop asks for one instruction at a time, so the budget running
/// out is the normal answer rather than a failure; carrying the state with it is
/// what lets a caller compare instruction by instruction. The error form stays
/// for the callers that treat an exhausted budget as a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionStop {
    /// The body returned.
    Returned(ExecutionState),
    /// The budget ran out, with the state the run reached.
    BudgetExhausted(ExecutionState),
}

/// Complete guest state observed after a reference execution terminates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutionState {
    /// Value returned to the caller (`X0` when `RET X30` returns to zero).
    pub result: u64,
    /// Final guest general-purpose registers `X0..=X30`.
    pub registers: [u64; 31],
    /// Final guest stack pointer.
    pub sp: u64,
    /// Final guest condition flags.
    pub flags: Nzcv,
}

impl ReferenceInterpreter {
    /// Decode one function and reject branches that leave its instruction body.
    pub fn compile(code: &[u8]) -> Result<Self, TranslationError> {
        Self::compile_at(code, 0)
    }

    /// Decode one function loaded at `guest_address`.
    ///
    /// PC-relative instructions resolve against this address.
    pub fn compile_at(code: &[u8], guest_address: u64) -> Result<Self, TranslationError> {
        if code.is_empty() {
            return Err(TranslationError::EmptyInput);
        }
        if !code.len().is_multiple_of(4) {
            let offset = code.len() / 4 * 4;
            return Err(TranslationError::TruncatedInstruction {
                offset,
                remaining: code.len() - offset,
            });
        }

        let words: Vec<u32> = code
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .collect();
        let instructions = words
            .iter()
            .enumerate()
            .map(|(index, word)| decode(*word, index * 4))
            .collect::<Result<Vec<_>, _>>()?;
        for (index, instruction) in instructions.iter().enumerate() {
            if let Some(displacement) = branch_displacement(*instruction) {
                validate_target(index, displacement, instructions.len())?;
            }
        }
        Ok(Self {
            instructions,
            words,
            guest_address,
            unit_bodies: None,
            unit_return_addresses: None,
        })
    }

    /// Decode bodies that call each other into one plan, entered at `entry`.
    ///
    /// The bodies share one step budget. A call records the return address as a
    /// guest address, and a return resolves it against every body in the unit,
    /// so a callee can return to its caller whichever body that is. A branch
    /// that names an address outside the unit is rejected when the plan is
    /// built, and a return is accepted only to the instruction after a call in
    /// the unit: a return to the end of a body, or to an instruction inside one
    /// that no call returns to, is `InvalidBranchTarget` when it runs, which is
    /// the same refusal the translator gives.
    pub fn compile_unit(bodies: &[(u64, &[u8])], entry: u64) -> Result<Self, TranslationError> {
        if bodies.is_empty() {
            return Err(TranslationError::EmptyInput);
        }
        let mut decoded: Vec<(u64, Vec<I>)> = Vec::with_capacity(bodies.len());
        let mut words: Vec<u32> = Vec::new();
        for (address, code) in bodies {
            if code.is_empty() {
                return Err(TranslationError::EmptyInput);
            }
            if !code.len().is_multiple_of(4) {
                let offset = code.len() / 4 * 4;
                return Err(TranslationError::TruncatedInstruction {
                    offset,
                    remaining: code.len() - offset,
                });
            }
            let body_words: Vec<u32> = code
                .as_chunks::<4>()
                .0
                .iter()
                .map(|chunk| u32::from_le_bytes(*chunk))
                .collect();
            let instructions = body_words
                .iter()
                .enumerate()
                .map(|(index, word)| decode(*word, index * 4))
                .collect::<Result<Vec<_>, _>>()?;
            words.extend_from_slice(&body_words);
            decoded.push((*address, instructions));
        }

        let mut addresses: Vec<u64> = Vec::new();
        for (base, instructions) in &decoded {
            for index in 0..instructions.len() {
                addresses.push(base + (index as u64) * 4);
            }
        }
        // Bodies may be given in any order; the address lookups below are
        // binary searches, so the list is sorted here rather than trusted.
        addresses.sort_unstable();
        for (base, instructions) in &decoded {
            for (index, instruction) in instructions.iter().enumerate() {
                if let Some(displacement) = branch_displacement(*instruction) {
                    // The displacement is relative to the instruction, so the
                    // address the branch names is the body's base plus the
                    // instruction's offset plus the displacement. A refusal
                    // names that address, never the body-relative offset.
                    let offset = (index as i64) * 4 + displacement;
                    let target = *base as i64 + offset;
                    if target < 0 || addresses.binary_search(&(target as u64)).is_err() {
                        return Err(TranslationError::InvalidBranchTarget { target });
                    }
                }
            }
        }

        let entry_index = decoded
            .iter()
            .position(|(base, instructions)| *base == entry && !instructions.is_empty())
            .ok_or(TranslationError::InvalidBranchTarget {
                target: entry as i64,
            })?;

        let mut order: Vec<usize> = Vec::with_capacity(decoded.len());
        order.push(entry_index);
        for index in 0..decoded.len() {
            if index != entry_index {
                order.push(index);
            }
        }

        let mut instructions = Vec::new();
        let mut unit_bodies = Vec::with_capacity(decoded.len());
        for &body_index in &order {
            let (base, body) = &decoded[body_index];
            unit_bodies.push((instructions.len(), *base));
            instructions.extend_from_slice(body);
        }

        let mut unit_return_addresses: Vec<u64> = Vec::new();
        for (base, body) in &decoded {
            for (index, instruction) in body.iter().enumerate() {
                // A return address is the instruction after a call, and which
                // encoding made the call does not matter: `BL` names its target
                // in the displacement and `BLR` reads it out of a register, and
                // both write the same kind of address to `X30`. Leaving `BLR` out
                // refused every return from a call made through a register, which
                // is a case the decoder has always produced.
                if matches!(
                    instruction,
                    I::BranchLink { .. } | I::BranchLinkRegister { .. }
                ) {
                    unit_return_addresses.push(base + (index as u64) * 4 + 4);
                }
            }
        }
        unit_return_addresses.sort_unstable();

        Ok(Self {
            instructions,
            words,
            guest_address: entry,
            unit_bodies: Some(unit_bodies),
            unit_return_addresses: Some(unit_return_addresses),
        })
    }

    /// The guest address of the instruction at `pc`.
    fn address_of(&self, pc: usize) -> Option<u64> {
        let bodies = self.unit_bodies.as_ref()?;
        let index = match bodies.binary_search_by_key(&pc, |(start, _)| *start) {
            Ok(index) => index,
            Err(0) => return None,
            Err(index) => index - 1,
        };
        let (start, base) = bodies[index];
        Some(base + ((pc - start) as u64) * 4)
    }

    /// The instruction index of a guest address, inside the unit.
    fn pc_of(&self, address: u64) -> Option<usize> {
        let bodies = self.unit_bodies.as_ref()?;
        for (start, base) in bodies {
            if address >= *base {
                let offset = address - base;
                if offset.is_multiple_of(4) {
                    let pc = *start + (offset / 4) as usize;
                    if pc < self.instructions.len() && self.address_of(pc) == Some(address) {
                        return Some(pc);
                    }
                }
            }
        }
        None
    }

    /// Resolve a branch displacement, in the unit's address space when there is
    /// one and in the body's offsets otherwise.
    fn target_pc(&self, pc: usize, displacement: i64) -> Result<usize, TranslationError> {
        if self.unit_bodies.is_some() {
            let address = self
                .address_of(pc)
                .ok_or(TranslationError::InvalidBranchTarget {
                    target: displacement,
                })?;
            let target = (address as i64) + displacement;
            if target < 0 {
                return Err(TranslationError::InvalidBranchTarget { target });
            }
            return self
                .pc_of(target as u64)
                .ok_or(TranslationError::InvalidBranchTarget { target });
        }
        branch_target(pc, displacement, self.instructions.len())
    }

    /// Turn a register's value into an instruction index, or refuse by name.
    ///
    /// The body is the only code this executor holds, so an address outside it
    /// is an address the engine has not resolved: `BR` and `BLR` to one are
    /// refused with the mnemonic, the register and the address, never followed.
    fn register_target_pc(
        &self,
        target: u64,
        mnemonic: &'static str,
        register: u8,
    ) -> Result<usize, TranslationError> {
        if !target.is_multiple_of(4) {
            return Err(TranslationError::IndirectCallOutsideBody {
                mnemonic,
                register,
                target,
            });
        }
        // A unit's bodies are not contiguous, so the address cannot be turned
        // into an index by subtracting the entry: each body is looked up by the
        // range it covers. A single body is the one-body case of the same
        // arithmetic, which is what this used to do for both.
        let bodies: Vec<(usize, u64)> = match &self.unit_bodies {
            Some(bodies) => bodies.clone(),
            None => vec![(0, self.guest_address)],
        };
        for (position, (first, base)) in bodies.iter().enumerate() {
            let length = match bodies.get(position + 1) {
                Some((next, _)) => next - first,
                None => self.instructions.len() - first,
            };
            let end = base + (length as u64) * 4;
            if target >= *base && target < end {
                let index = first + usize::try_from((target - base) / 4).unwrap_or(0);
                return Ok(index);
            }
        }
        Err(TranslationError::IndirectCallOutsideBody {
            mnemonic,
            register,
            target,
        })
    }

    /// Execute with six System V integer arguments and an explicit step budget.
    ///
    /// The reference model initializes ARM64 X0-X5 from the host arguments,
    /// X6-X30 to zero, and SP to the top of the sandbox stack. Guest pointer
    /// arguments are virtual addresses into `memory`, never host pointers.
    ///
    /// `X30 == 0` ends the body here, and that is this model's own contract
    /// rather than the chain's rule: the reference executor runs one body with
    /// no chain and no host frame, so "the body returned" has to be a value the
    /// body can hold. The chain's rule is the dispatcher's, and it is stricter -
    /// a `ret` to zero there is a return to an address no body starts at, and
    /// faults.
    pub fn execute(
        &self,
        arguments: [u64; 6],
        memory: &mut GuestMemory,
        max_steps: usize,
    ) -> Result<u64, TranslationError> {
        self.execute_with_state(arguments, memory, max_steps)
            .map(|state| state.result)
    }

    /// Execute like [`Self::execute`] and also return the final guest state.
    ///
    /// The guest memory in `memory` is mutated in place; callers that need a
    /// memory image comparison can clone it before the call.
    pub fn execute_with_state(
        &self,
        arguments: [u64; 6],
        memory: &mut GuestMemory,
        max_steps: usize,
    ) -> Result<ExecutionState, TranslationError> {
        let mut registers = [0u64; 31];
        registers[..6].copy_from_slice(&arguments);
        let sp = memory.stack_pointer();
        let state = GuestState {
            registers,
            sp,
            flags: Nzcv::default(),
        };
        self.execute_from_state(&state, memory, max_steps)
    }

    /// Execute from a complete guest state, which is what a replay of a body
    /// needs: a state that arrived from the translated path carries registers
    /// beyond the six arguments, a stack pointer of its own and flags.
    pub fn execute_from_state(
        &self,
        state: &GuestState,
        memory: &mut GuestMemory,
        max_steps: usize,
    ) -> Result<ExecutionState, TranslationError> {
        match self.execute_stepwise(state, memory, max_steps)? {
            ExecutionStop::Returned(state) => Ok(state),
            ExecutionStop::BudgetExhausted(_) => {
                Err(TranslationError::StepBudgetExceeded { max_steps })
            }
        }
    }

    /// Execute from a complete guest state and report how the run stopped,
    /// which is what a single-step caller needs: a budget that runs out hands
    /// back the state it reached instead of an error that discards it.
    pub fn execute_stepwise(
        &self,
        state: &GuestState,
        memory: &mut GuestMemory,
        max_steps: usize,
    ) -> Result<ExecutionStop, TranslationError> {
        let budget = max_steps.min(MAX_EXECUTION_STEPS);
        if budget == 0 {
            return Err(TranslationError::StepBudgetExceeded { max_steps: budget });
        }
        let mut registers = state.registers;
        let mut sp = state.sp;
        let mut nzcv = state.flags;
        let mut pc = 0usize;

        for _ in 0..budget {
            let instruction =
                *self
                    .instructions
                    .get(pc)
                    .ok_or(TranslationError::InvalidBranchTarget {
                        target: (pc as i64) * 4,
                    })?;
            let next_pc = pc + 1;
            pc = match instruction {
                // Hints and BTI landing pads retire without changing state.
                I::Hint { .. } => next_pc,
                // A barrier orders accesses between observers, and the
                // reference interpreter has one observer: nothing to emit.
                I::Barrier { .. } => next_pc,
                I::ExtendedArithmetic {
                    rd,
                    rn,
                    rm,
                    option,
                    amount,
                    subtract,
                    set_flags,
                    wide,
                } => {
                    // With `S` set every field of 31 is the zero register; with
                    // `S` clear the 64-bit form reads and writes the stack
                    // pointer through `Rn` and `Rd`.
                    let from_sp = !set_flags && wide;
                    let left = if from_sp && rn == 31 {
                        sp
                    } else if wide {
                        read_zero_register(&registers, rn)
                    } else {
                        u64::from(read_zero_register(&registers, rn) as u32)
                    };
                    let right = if wide {
                        read_zero_register(&registers, rm)
                    } else {
                        u64::from(read_zero_register(&registers, rm) as u32)
                    };
                    let extended = extend_operand(right, option, amount);
                    let extended = if wide {
                        extended
                    } else {
                        u64::from(extended as u32)
                    };
                    let (value, carry, overflow) = if subtract {
                        let value = if wide {
                            left.wrapping_sub(extended)
                        } else {
                            u64::from((left as u32).wrapping_sub(extended as u32))
                        };
                        let mask = if wide { u64::MAX } else { u64::from(u32::MAX) };
                        let sign = if wide { 1u64 << 63 } else { 1u64 << 31 };
                        let overflow = ((left ^ extended) & (left ^ value) & sign) != 0;
                        (value & mask, left >= extended, overflow)
                    } else {
                        let value = if wide {
                            left.wrapping_add(extended)
                        } else {
                            u64::from((left as u32).wrapping_add(extended as u32))
                        };
                        let mask = if wide { u64::MAX } else { u64::from(u32::MAX) };
                        let sign = if wide { 1u64 << 63 } else { 1u64 << 31 };
                        let carry = u128::from(left) + u128::from(extended) > u128::from(mask);
                        let overflow = (!(left ^ extended) & (left ^ value) & sign) != 0;
                        (value & mask, carry, overflow)
                    };
                    if from_sp && rd == 31 {
                        sp = value;
                    } else {
                        write_register(&mut registers, rd, value);
                    }
                    if set_flags {
                        let sign = if wide { 1u64 << 63 } else { 1u64 << 31 };
                        nzcv = Nzcv {
                            n: value & sign != 0,
                            z: value == 0,
                            c: carry,
                            v: overflow,
                        };
                    }
                    next_pc
                }
                // The engine surfaces the exception rather than answering it:
                // the interpreter stops where the translated block stops, with
                // the same kind and the same immediate.
                I::Exception { kind, immediate } => {
                    return Err(TranslationError::GuestException { kind, immediate });
                }
                I::VectorLoadStore {
                    rt,
                    rn,
                    offset,
                    load,
                    width,
                } => {
                    let base = read_sp_register(&registers, sp, rn);
                    let address = add_signed(base, offset)?;
                    if load {
                        // A scalar load zeroes the rest of the register; only
                        // the 128-bit form fills all sixteen bytes.
                        let mut value = [0u8; 16];
                        if width == 16 {
                            let low = memory.read_width(address, 8)?;
                            let high = memory.read_width(address + 8, 8)?;
                            value[..8].copy_from_slice(&low.to_le_bytes());
                            value[8..].copy_from_slice(&high.to_le_bytes());
                        } else {
                            let loaded = memory.read_width(address, u64::from(width))?;
                            value[..width as usize]
                                .copy_from_slice(&loaded.to_le_bytes()[..width as usize]);
                        }
                        memory.set_vector_register(rt as usize, value);
                    } else {
                        let value = memory.vector_register(rt as usize);
                        if width == 16 {
                            let low =
                                u64::from_le_bytes(value[..8].try_into().expect("eight bytes"));
                            let high =
                                u64::from_le_bytes(value[8..].try_into().expect("eight bytes"));
                            memory.write_width(address, 8, low)?;
                            memory.write_width(address + 8, 8, high)?;
                        } else {
                            let mut bytes = [0u8; 8];
                            bytes.copy_from_slice(&value[..8]);
                            let low = u64::from_le_bytes(bytes);
                            memory.write_width(address, u64::from(width), low)?;
                        }
                    }
                    next_pc
                }
                // `fadd`, `fsub`, `fmul` and `fdiv` at either precision: the
                // reference computes the same operation on `f32` or `f64`, and
                // writes a whole sixteen-byte register with the bytes above the
                // value's width zeroed, because a scalar write clears them.
                I::FpArithmetic {
                    rd,
                    rn,
                    rm,
                    op,
                    double,
                } => {
                    let mut bytes = [0u8; 16];
                    if double {
                        let a = f64::from_le_bytes(
                            memory.vector_register(rn as usize)[..8].try_into().unwrap(),
                        );
                        let b = f64::from_le_bytes(
                            memory.vector_register(rm as usize)[..8].try_into().unwrap(),
                        );
                        let value = match op {
                            FpArithmeticOperation::Add => a + b,
                            FpArithmeticOperation::Sub => a - b,
                            FpArithmeticOperation::Mul => a * b,
                            FpArithmeticOperation::Div => a / b,
                        };
                        bytes[..8].copy_from_slice(&value.to_le_bytes());
                    } else {
                        let a = f32::from_le_bytes(
                            memory.vector_register(rn as usize)[..4].try_into().unwrap(),
                        );
                        let b = f32::from_le_bytes(
                            memory.vector_register(rm as usize)[..4].try_into().unwrap(),
                        );
                        let value = match op {
                            FpArithmeticOperation::Add => a + b,
                            FpArithmeticOperation::Sub => a - b,
                            FpArithmeticOperation::Mul => a * b,
                            FpArithmeticOperation::Div => a / b,
                        };
                        bytes[..4].copy_from_slice(&value.to_le_bytes());
                    }
                    memory.set_vector_register(rd as usize, bytes);
                    next_pc
                }
                I::FpConvert { rd, rn, op, wide } => {
                    use crate::arm64::FpConvertOperation as Op;
                    match op {
                        Op::IntToFloatSigned | Op::IntToFloatUnsigned => {
                            let source = if wide {
                                read_register(&registers, rn)
                            } else {
                                read_register(&registers, rn) & 0xffff_ffff
                            };
                            let value = match (op, wide) {
                                (Op::IntToFloatSigned, true) => (source as i64) as f64,
                                (Op::IntToFloatSigned, false) => (source as u32 as i32) as f64,
                                (Op::IntToFloatUnsigned, true) => source as f64,
                                _ => (source as u32) as f64,
                            };
                            let mut register = [0u8; 16];
                            register[..8].copy_from_slice(&value.to_le_bytes());
                            memory.set_vector_register(rd as usize, register);
                        }
                        Op::FloatToIntSigned | Op::FloatToIntUnsigned => {
                            let value = f64::from_le_bytes(
                                memory.vector_register(rn as usize)[..8].try_into().unwrap(),
                            );
                            let result = match (op, wide) {
                                (Op::FloatToIntSigned, true) => value as i64 as u64,
                                (Op::FloatToIntSigned, false) => value as i32 as u64,
                                (Op::FloatToIntUnsigned, true) => value as u64,
                                _ => value as u32 as u64,
                            };
                            write_register(&mut registers, rd, result);
                        }
                    }
                    next_pc
                }
                I::FpMoveImmediate { rd, value, double } => {
                    let mut register = [0u8; 16];
                    if double {
                        register[..8].copy_from_slice(&value.to_le_bytes());
                    } else {
                        register[..4].copy_from_slice(&value.to_le_bytes()[..4]);
                    }
                    memory.set_vector_register(rd as usize, register);
                    next_pc
                }
                // `fcvt` between the two formats: the value is rounded to the
                // destination's precision, which is the architecture's current
                // rounding mode - nearest, ties to even - the same one a Rust
                // cast uses.
                I::FpConvertFormat { rd, rn, to_double } => {
                    let source = memory.vector_register(rn as usize);
                    let mut register = [0u8; 16];
                    if to_double {
                        let value = f32::from_le_bytes(source[..4].try_into().unwrap()) as f64;
                        register[..8].copy_from_slice(&value.to_le_bytes());
                    } else {
                        let value = f64::from_le_bytes(source[..8].try_into().unwrap()) as f32;
                        register[..4].copy_from_slice(&value.to_le_bytes());
                    }
                    memory.set_vector_register(rd as usize, register);
                    next_pc
                }
                I::FpConditionalSelect {
                    rd,
                    rn,
                    rm,
                    condition,
                    double,
                } => {
                    let source = if condition_holds(nzcv, condition) {
                        rn
                    } else {
                        rm
                    };
                    let value = memory.vector_register(source as usize);
                    let width = if double { 8 } else { 4 };
                    let mut destination = [0u8; 16];
                    destination[..width].copy_from_slice(&value[..width]);
                    memory.set_vector_register(rd as usize, destination);
                    next_pc
                }
                I::FpCompare {
                    rn,
                    rm,
                    with_zero,
                    signaling: _,
                } => {
                    let a = f64::from_le_bytes(
                        memory.vector_register(rn as usize)[..8].try_into().unwrap(),
                    );
                    let b = if with_zero {
                        0.0
                    } else {
                        f64::from_le_bytes(
                            memory.vector_register(rm as usize)[..8].try_into().unwrap(),
                        )
                    };
                    // The architecture's comparison flags: `N` is zero, `C` is
                    // "greater than or equal" and is one when the operands are
                    // unordered, and `V` says the operands were unordered.
                    let unordered = a.is_nan() || b.is_nan();
                    nzcv = Nzcv {
                        n: false,
                        z: a == b,
                        // `C` is "greater than or equal", and the architecture
                        // makes it one when the operands are unordered. Writing
                        // `a >= b` alone answers zero there, which is the
                        // divergence from the translator that the differential
                        // found the moment a fixture contained an `fcmp`.
                        c: unordered || a >= b,
                        v: unordered,
                    };
                    next_pc
                }
                // `fneg` and `fabs`: the sign bit, not the value, so `-0.0`
                // and a NaN payload come through unchanged.
                I::FpNegate {
                    rd,
                    rn,
                    absolute,
                    double,
                } => {
                    let mut value = memory.vector_register(rn as usize);
                    // The sign bit is the top bit of the value's own width: bit
                    // 31 of the low word for an `S` register, bit 63 for a `D`.
                    // Reaching for bit 63 on a single would read a byte the
                    // value does not have.
                    let sign = if double { 7 } else { 3 };
                    if absolute {
                        value[sign] &= 0x7f;
                    } else {
                        value[sign] ^= 0x80;
                    }
                    value[if double { 8 } else { 4 }..].fill(0);
                    memory.set_vector_register(rd as usize, value);
                    next_pc
                }
                // `FMOV`: a move between the two register files, or between two
                // floating-point registers. Both write paths start from the
                // destination register: a scalar write zeroes the bytes above
                // its width, and the element write keeps the low half it finds
                // there. The source is read before the destination is written,
                // because the two fields may name the same register.
                I::FpMove {
                    rd,
                    rn,
                    form,
                    width,
                } => {
                    let width = usize::from(width);
                    match form {
                        FpMoveForm::ScalarToScalar => {
                            let source = memory.vector_register(rn as usize);
                            let mut value = [0u8; 16];
                            value[..width].copy_from_slice(&source[..width]);
                            memory.set_vector_register(rd as usize, value);
                        }
                        FpMoveForm::GprToScalar => {
                            let source = read_register(&registers, rn);
                            let mut value = [0u8; 16];
                            value[..width].copy_from_slice(&source.to_le_bytes()[..width]);
                            memory.set_vector_register(rd as usize, value);
                        }
                        FpMoveForm::ScalarToGpr => {
                            let source = memory.vector_register(rn as usize);
                            let mut bytes = [0u8; 8];
                            bytes[..width].copy_from_slice(&source[..width]);
                            write_register(&mut registers, rd, u64::from_le_bytes(bytes));
                        }
                        FpMoveForm::ElementToGpr => {
                            let source = memory.vector_register(rn as usize);
                            let mut bytes = [0u8; 8];
                            bytes.copy_from_slice(&source[8..16]);
                            write_register(&mut registers, rd, u64::from_le_bytes(bytes));
                        }
                        FpMoveForm::GprToElement => {
                            let source = read_register(&registers, rn);
                            let mut value = memory.vector_register(rd as usize);
                            value[8..].copy_from_slice(&source.to_le_bytes());
                            memory.set_vector_register(rd as usize, value);
                        }
                    }
                    next_pc
                }
                // The reference interpreter does not run the vector pair: it
                // exists here so the decoder's class can be checked against the
                // whole image, and the translator refuses it until it is
                // lowered.
                I::MultiplyLong {
                    rd,
                    rn,
                    rm,
                    ra,
                    subtract,
                    signed,
                } => {
                    let (a, b) = (read_register(&registers, rn), read_register(&registers, rm));
                    let product = if signed {
                        ((a as u32 as i32 as i64).wrapping_mul(b as u32 as i32 as i64)) as u64
                    } else {
                        u64::from(a as u32).wrapping_mul(u64::from(b as u32))
                    };
                    let accumulator = read_register(&registers, ra);
                    let value = if subtract {
                        accumulator.wrapping_sub(product)
                    } else {
                        accumulator.wrapping_add(product)
                    };
                    write_register(&mut registers, rd, value);
                    next_pc
                }
                I::LoadExclusive { rt, rn, width } => {
                    let address = effective_address(&registers, sp, rn, 0)?;
                    let value = memory.read_exclusive(address, u64::from(width))?;
                    write_register(&mut registers, rt, value);
                    next_pc
                }
                I::StoreExclusive { rs, rt, rn, width } => {
                    let address = effective_address(&registers, sp, rn, 0)?;
                    let value = read_zero_register(&registers, rt);
                    let status = memory.write_exclusive(address, u64::from(width), value)?;
                    write_register(&mut registers, rs, status);
                    next_pc
                }
                I::Swap { rs, rt, rn, width } => {
                    // One thread, so the ordering bits change nothing: the swap
                    // is a read and a write. The old value goes to `Rt` and the
                    // register's value goes to memory, and doing either without
                    // the other is a swap that silently loses half its work.
                    let base = read_sp_register(&registers, sp, rn);
                    let width = u64::from(width);
                    let loaded = memory.read_width(base, width)?;
                    let value = read_register(&registers, rs);
                    let value = if width == 8 {
                        value
                    } else {
                        value & ((1u64 << (width * 8)) - 1)
                    };
                    memory.write_width(base, width, value)?;
                    write_register(&mut registers, rt, loaded);
                    next_pc
                }
                I::CompareAndSwap { rs, rt, rn, wide } => {
                    // The reference interpreter computes what the translator
                    // must: compare, store on a match, write the load back on a
                    // mismatch. One thread, so the ordering bits change nothing.
                    let width = if wide { 8u64 } else { 4 };
                    let base = read_sp_register(&registers, sp, rn);
                    let loaded = memory.read_width(base, width)?;
                    let expected = read_register(&registers, rs);
                    let expected = if wide {
                        expected
                    } else {
                        expected & u64::from(u32::MAX)
                    };
                    if loaded == expected {
                        let value = read_register(&registers, rt);
                        let value = if wide {
                            value
                        } else {
                            value & u64::from(u32::MAX)
                        };
                        memory.write_width(base, width, value)?;
                    } else {
                        // The architecture puts the observed value in `Rs`, the
                        // compare register: that is how a retry loop learns what
                        // memory held. `Rt` keeps the value it would have stored.
                        write_register(&mut registers, rs, loaded);
                    }
                    next_pc
                }
                I::Bitfield {
                    rd,
                    rn,
                    immr,
                    imms,
                    op,
                    wide,
                } => {
                    // The reference interpreter is where the translator's answer
                    // is checked, so it computes the same three operations the
                    // same way: rotate, mask, then extend or insert.
                    let source = read_register(&registers, rn);
                    let source = if wide {
                        source
                    } else {
                        source & u64::from(u32::MAX)
                    };
                    // The rotate is within the width: a 32-bit form that
                    // rotated the 64-bit register would bring the field's bits
                    // down by the wrong amount, and for `BFI` with a high `immr`
                    // it puts the field outside the mask entirely.
                    let rotated = if immr == 0 {
                        source
                    } else if wide {
                        source.rotate_right(u32::from(immr) % 64)
                    } else {
                        u64::from((source as u32).rotate_right(u32::from(immr) % 32))
                    };
                    // The field's width is not always `imms + 1`. When the field
                    // does not wrap (`imms >= immr`) it starts at `immr`, so it
                    // is `imms - immr + 1` bits wide: `lsr w0, w0, #27` is
                    // `ubfm w0, w0, #27, #31`, a five-bit field, not a 32-bit
                    // one. Masking 32 bits there keeps the rotated-in bits and
                    // turns the shift into a rotate.
                    let width = if imms >= immr {
                        u32::from(imms - immr) + 1
                    } else {
                        u32::from(imms) + 1
                    };
                    let ones = if width >= 64 {
                        u64::MAX
                    } else {
                        (1u64 << width) - 1
                    };
                    // The extend forms put the field at the bottom of the result,
                    // so the mask is the field's own ones. The insert form puts
                    // the field back where it came from, which is those ones
                    // rotated right by `immr` and, when the field wraps, round
                    // the top with it: `bfi x0, x1, #51, #1` writes bit 51, not
                    // bit 0, and that difference is a plausible wrong answer
                    // rather than a fault.
                    // `BFM` is two aliases and the alias decides where the
                    // field lands: `imms >= immr` is `BFXIL`, whose field goes
                    // to bit 0 and whose mask is the field's own ones;
                    // `imms < immr` is `BFI`, whose field goes to bit
                    // `datasize - immr` and whose mask is the ones rotated right
                    // by `immr`. The rotation of the source above serves both.
                    let mask = if imms < immr {
                        if wide {
                            ones.rotate_right(u32::from(immr) % 64)
                        } else {
                            u64::from((ones as u32).rotate_right(u32::from(immr) % 32))
                        }
                    } else {
                        ones
                    };
                    let field = rotated & mask;
                    let value = match op {
                        crate::arm64::BitfieldOperation::Unsigned => field,
                        crate::arm64::BitfieldOperation::Signed => {
                            // Sign-extend from the field's own top bit, which is
                            // `width - 1` after the mask, not `imms`.
                            let shift = 64 - width;
                            (((field << shift) as i64) >> shift) as u64
                        }
                        crate::arm64::BitfieldOperation::Insert => {
                            // A 32-bit form keeps only the destination's low
                            // word, because the write that follows clears the
                            // upper half.
                            let destination = if wide {
                                read_register(&registers, rd)
                            } else {
                                read_register(&registers, rd) & u64::from(u32::MAX)
                            };
                            (destination & !mask) | field
                        }
                    };
                    write_register(&mut registers, rd, value);
                    next_pc
                }
                // Both of these have a lowering, so the translated path runs
                // them and this one does not. The refusal says so, and names the
                // word: a placeholder word here would read as a decoder refusal
                // for an instruction the decoder accepts.
                I::WriteSystemRegister { .. } | I::DataCacheZero { .. } => {
                    return Err(TranslationError::NotExecuted {
                        word: self.words[pc],
                        offset: pc * 4,
                    });
                }
                I::ConditionalCompare {
                    rn,
                    rm,
                    cond,
                    nzcv: taken_when_false,
                    subtract,
                    immediate,
                    wide,
                } => {
                    if condition_holds(nzcv, cond) {
                        let bits = if wide { 64u32 } else { 32 };
                        let mask = if wide { u64::MAX } else { u64::from(u32::MAX) };
                        let left = read_zero_register(&registers, rn) & mask;
                        // In the immediate form the field is the five-bit
                        // unsigned immediate, so 31 compares against 31.
                        let right = if immediate {
                            u64::from(rm)
                        } else {
                            read_zero_register(&registers, rm) & mask
                        };
                        let sign = 1u64 << (bits - 1);
                        let (result, carry, overflow) = if subtract {
                            let result = left.wrapping_sub(right) & mask;
                            // Guest C after a subtract is "no borrow".
                            let overflow = ((left ^ right) & (left ^ result) & sign) != 0;
                            (result, left >= right, overflow)
                        } else {
                            let result = left.wrapping_add(right) & mask;
                            let carry = u128::from(left) + u128::from(right) > u128::from(mask);
                            let overflow = (!(left ^ right) & (left ^ result) & sign) != 0;
                            (result, carry, overflow)
                        };
                        nzcv = Nzcv {
                            n: result & sign != 0,
                            z: result == 0,
                            c: carry,
                            v: overflow,
                        };
                    } else {
                        nzcv = Nzcv {
                            n: taken_when_false & 0b1000 != 0,
                            z: taken_when_false & 0b0100 != 0,
                            c: taken_when_false & 0b0010 != 0,
                            v: taken_when_false & 0b0001 != 0,
                        };
                    }
                    next_pc
                }
                I::VectorLoadStorePair {
                    rt,
                    rt2,
                    rn,
                    offset,
                    load,
                    mode,
                    width,
                } => {
                    // The pair, one element at a time. The offset form and the
                    // pre-index form access at base + offset; post-index
                    // accesses at the base and writes the sum back afterwards.
                    // The 32-, 64- and 128-bit pairs all exist; the scalar
                    // ones zero the rest of the register, as every scalar
                    // vector load does.
                    if !matches!(width, 4 | 8 | 16) {
                        return Err(TranslationError::NotExecuted {
                            word: self.words[pc],
                            offset: pc * 4,
                        });
                    }
                    let base = read_sp_register(&registers, sp, rn);
                    let element_base = if mode == crate::arm64::AddressMode::PostIndex {
                        0
                    } else {
                        offset
                    };
                    for (index, register) in [rt, rt2].into_iter().enumerate() {
                        let address =
                            add_signed(base, element_base + (index as i64) * i64::from(width))?;
                        if load {
                            let mut value = [0u8; 16];
                            if width == 16 {
                                let low = memory.read_width(address, 8)?;
                                let high = memory.read_width(address + 8, 8)?;
                                value[..8].copy_from_slice(&low.to_le_bytes());
                                value[8..].copy_from_slice(&high.to_le_bytes());
                            } else {
                                let loaded = memory.read_width(address, u64::from(width))?;
                                value[..width as usize]
                                    .copy_from_slice(&loaded.to_le_bytes()[..width as usize]);
                            }
                            memory.set_vector_register(register as usize, value);
                        } else {
                            let value = memory.vector_register(register as usize);
                            if width == 16 {
                                let low =
                                    u64::from_le_bytes(value[..8].try_into().expect("eight bytes"));
                                let high =
                                    u64::from_le_bytes(value[8..].try_into().expect("eight bytes"));
                                memory.write_width(address, 8, low)?;
                                memory.write_width(address + 8, 8, high)?;
                            } else {
                                let low =
                                    u64::from_le_bytes(value[..8].try_into().expect("eight bytes"));
                                memory.write_width(address, u64::from(width), low)?;
                            }
                        }
                    }
                    if matches!(
                        mode,
                        crate::arm64::AddressMode::PreIndex | crate::arm64::AddressMode::PostIndex
                    ) {
                        let moved = add_signed(base, offset)?;
                        write_sp_register(&mut registers, &mut sp, rn, moved);
                    }
                    next_pc
                }
                I::AtomicLoadAdd {
                    rt,
                    rn,
                    rs,
                    width,
                    acquire: _,
                    release: _,
                } => {
                    // One guest thread, so this is a load, an add and a store:
                    // the ordering bits have nothing to order against. See
                    // `translator::atomic_load_add_helper` for the promise this
                    // rests on.
                    let base = if rn == 31 { sp } else { registers[rn as usize] };
                    let addend = if rs == 31 { 0 } else { registers[rs as usize] };
                    let mask = if width == 8 {
                        u64::MAX
                    } else {
                        (1u64 << (u32::from(width) * 8)) - 1
                    };
                    let old = memory.read_width(base, u64::from(width))? & mask;
                    memory.write_width(base, u64::from(width), old.wrapping_add(addend) & mask)?;
                    if rt != 31 {
                        registers[rt as usize] = old;
                    }
                    next_pc
                }
                I::VectorCompareZero { rd, rn, q } => {
                    // Each lane is all ones when the source lane is zero and
                    // zero otherwise, which is what the manual's loop says.
                    let source = memory.vector_register(rn as usize);
                    let mut out = [0u8; 16];
                    let lanes = if q { 16usize } else { 8 };
                    for lane in 0..lanes {
                        out[lane] = if source[lane] == 0 { 0xff } else { 0x00 };
                    }
                    memory.set_vector_register(rd as usize, out);
                    next_pc
                }
                I::VectorWriteback {
                    rt,
                    rn,
                    offset,
                    store,
                    post,
                } => {
                    let base = read_sp_register(&registers, sp, rn);
                    // Pre-index accesses at `base + offset` and writes that address
                    // back; post-index accesses at `base` and writes `base + offset`
                    // back after. The write happens on the same side of the access as
                    // the architecture puts it, so a fault leaves the base where a
                    // kernel would.
                    let (address, updated) = if post {
                        (base, add_signed(base, offset)?)
                    } else {
                        let address = add_signed(base, offset)?;
                        (address, address)
                    };
                    if !post {
                        write_sp_register(&mut registers, &mut sp, rn, updated);
                    }
                    if store {
                        let value = memory.vector_register(rt as usize);
                        let low = u64::from_le_bytes(value[..8].try_into().unwrap());
                        let high = u64::from_le_bytes(value[8..].try_into().unwrap());
                        memory.write_width(address, 8, low)?;
                        memory.write_width(address + 8, 8, high)?;
                    } else {
                        let low = memory.read_width(address, 8)?;
                        let high = memory.read_width(address + 8, 8)?;
                        let mut value = [0u8; 16];
                        value[..8].copy_from_slice(&low.to_le_bytes());
                        value[8..].copy_from_slice(&high.to_le_bytes());
                        memory.set_vector_register(rt as usize, value);
                    }
                    if post {
                        write_sp_register(&mut registers, &mut sp, rn, updated);
                    }
                    next_pc
                }
                I::NarrowShift { rd, rn, shift } => {
                    // Each destination byte is the low byte of one 16-bit lane
                    // shifted right, and the upper half of the destination is
                    // cleared because SHRN writes only the lower half.
                    let source = memory.vector_register(rn as usize);
                    let mut out = [0u8; 16];
                    for lane in 0..8usize {
                        let wide = u16::from_le_bytes([source[lane * 2], source[lane * 2 + 1]]);
                        out[lane] = (wide >> shift) as u8;
                    }
                    memory.set_vector_register(rd as usize, out);
                    next_pc
                }
                I::NarrowArithmetic {
                    rd,
                    rn,
                    rm,
                    q,
                    size,
                    subtract,
                    round,
                } => {
                    // The manual's loop, lane by lane: add or subtract the two
                    // source elements at their own width, add the rounding
                    // constant when the form asks for it, shift the sum right
                    // by one destination element and keep that many bits. The
                    // sources are whole 128-bit registers either way; `q` picks
                    // which half of the destination receives the result, and
                    // the lower half is cleared when it is the upper one being
                    // written.
                    let first = memory.vector_register(rn as usize);
                    let second = memory.vector_register(rm as usize);
                    let element = usize::from(size);
                    let source_element = element * 2;
                    let shift = (element * 8) as u32;
                    let mask = (1u64 << shift) - 1;
                    let rounding = if round { 1u64 << (shift - 1) } else { 0 };
                    let mut out = if q {
                        memory.vector_register(rd as usize)
                    } else {
                        [0u8; 16]
                    };
                    let base = if q { 8 } else { 0 };
                    for lane in 0..(8 / element) {
                        let at = lane * source_element;
                        let mut left = 0u64;
                        let mut right = 0u64;
                        for byte in 0..source_element {
                            left |= u64::from(first[at + byte]) << (byte * 8);
                            right |= u64::from(second[at + byte]) << (byte * 8);
                        }
                        let sum = if subtract {
                            left.wrapping_sub(right)
                        } else {
                            left.wrapping_add(right)
                        };
                        let narrowed = sum.wrapping_add(rounding) >> shift & mask;
                        let bytes = narrowed.to_le_bytes();
                        let into = base + lane * element;
                        out[into..into + element].copy_from_slice(&bytes[..element]);
                    }
                    memory.set_vector_register(rd as usize, out);
                    next_pc
                }
                I::VectorLoadStructure {
                    rt,
                    rn,
                    bytes,
                    writeback,
                    index,
                } => {
                    let base = read_sp_register(&registers, sp, rn);
                    let low = memory.read_width(base, 8)?;
                    let high = memory.read_width(base + 8, 8)?;
                    let mut value = [0u8; 16];
                    value[..8].copy_from_slice(&low.to_le_bytes());
                    value[8..].copy_from_slice(&high.to_le_bytes());
                    memory.set_vector_register(rt as usize, value);
                    // The base advances only after the load succeeded, and only
                    // when the encoding asked for it: bit 23 of the word is the
                    // writeback, and `LD1 {Vt.16B}, [Xn]` leaves the base alone.
                    if writeback {
                        // The post-index form advances by the immediate when the
                        // encoding names no register, and by that register's
                        // value when it does.
                        let advance = match index {
                            Some(rm) => read_zero_register(&registers, rm),
                            None => u64::from(bytes),
                        };
                        write_sp_register(&mut registers, &mut sp, rn, base.wrapping_add(advance));
                    }
                    next_pc
                }
                I::VectorLoadStructurePair {
                    rt,
                    rt2,
                    rn,
                    writeback,
                    index,
                } => {
                    let base = read_sp_register(&registers, sp, rn);
                    // Both halves are read before either register is written, so a
                    // fault on the second half leaves the first register as it was.
                    let first = read_sixteen(memory, base)?;
                    let second = read_sixteen(memory, base.wrapping_add(16))?;
                    memory.set_vector_register(rt as usize, first);
                    memory.set_vector_register(rt2 as usize, second);
                    if writeback {
                        let advance = match index {
                            Some(rm) => read_zero_register(&registers, rm),
                            None => 32,
                        };
                        write_sp_register(&mut registers, &mut sp, rn, base.wrapping_add(advance));
                    }
                    next_pc
                }
                I::VectorModifiedImmediate { rd, q, pattern } => {
                    let mut out = [0u8; 16];
                    out[..8].copy_from_slice(&pattern.to_le_bytes());
                    if q {
                        out[8..].copy_from_slice(&pattern.to_le_bytes());
                    }
                    memory.vector_registers[rd as usize] = out;
                    next_pc
                }
                I::VectorDuplicate {
                    rd,
                    rn,
                    q,
                    size,
                    index,
                } => {
                    let source = memory.vector_register(rn as usize);
                    let start = index as usize * size as usize;
                    let lane = &source[start..start + size as usize];
                    let mut out = [0u8; 16];
                    let lanes = if q { 16 / size } else { 8 / size };
                    for lane_index in 0..lanes {
                        let at = lane_index as usize * size as usize;
                        out[at..at + size as usize].copy_from_slice(lane);
                    }
                    if !q {
                        let previous = memory.vector_register(rd as usize);
                        out[8..].copy_from_slice(&previous[8..]);
                    }
                    memory.set_vector_register(rd as usize, out);
                    next_pc
                }
                I::VectorDuplicateGeneral { rd, rn, q, size } => {
                    // The general form broadcasts a general-purpose register,
                    // not a vector lane: the low `size` bytes of `Rn` fill every
                    // lane. Reading `Rn` as a vector register here is what made
                    // `strchr` match its terminator for every needle.
                    let value = registers[rn as usize].to_le_bytes();
                    let mut out = [0u8; 16];
                    let lanes = if q { 16 / size } else { 8 / size } as usize;
                    for lane_index in 0..lanes {
                        let at = lane_index * size as usize;
                        out[at..at + size as usize].copy_from_slice(&value[..size as usize]);
                    }
                    if !q {
                        let previous = memory.vector_register(rd as usize);
                        out[8..].copy_from_slice(&previous[8..]);
                    }
                    memory.set_vector_register(rd as usize, out);
                    next_pc
                }
                I::VectorLoadStoreRegisterOffset {
                    rt,
                    rn,
                    rm,
                    width,
                    load,
                    extend,
                    shift,
                } => {
                    // The index register, extended the way the encoding says and
                    // shifted by the access width when `S` is set. `Rm` of 31 is
                    // `xzr`, which is a zero offset and not a register.
                    let base = read_sp_register(&registers, sp, rn);
                    let raw = if rm == 31 {
                        0
                    } else {
                        read_register(&registers, rm)
                    };
                    let index = match extend {
                        crate::arm64::IndexExtend::Lsl | crate::arm64::IndexExtend::Sxtx => raw,
                        crate::arm64::IndexExtend::Uxtw => raw & 0xffff_ffff,
                        crate::arm64::IndexExtend::Sxtw => (raw as u32 as i32 as i64) as u64,
                    };
                    let offset = (index as i64).wrapping_shl(u32::from(shift));
                    let address = add_signed(base, offset)?;
                    if load {
                        let mut value = [0u8; 16];
                        if width == 16 {
                            let low = memory.read_width(address, 8)?;
                            let high = memory.read_width(address + 8, 8)?;
                            value[..8].copy_from_slice(&low.to_le_bytes());
                            value[8..].copy_from_slice(&high.to_le_bytes());
                        } else {
                            let loaded = memory.read_width(address, u64::from(width))?;
                            value[..width as usize]
                                .copy_from_slice(&loaded.to_le_bytes()[..width as usize]);
                        }
                        memory.set_vector_register(rt as usize, value);
                    } else {
                        let value = memory.vector_register(rt as usize);
                        if width == 16 {
                            let low =
                                u64::from_le_bytes(value[..8].try_into().expect("eight bytes"));
                            let high =
                                u64::from_le_bytes(value[8..].try_into().expect("eight bytes"));
                            memory.write_width(address, 8, low)?;
                            memory.write_width(address + 8, 8, high)?;
                        } else {
                            let mut bytes = [0u8; 8];
                            bytes.copy_from_slice(&value[..8]);
                            let low = u64::from_le_bytes(bytes);
                            memory.write_width(address, u64::from(width), low)?;
                        }
                    }
                    next_pc
                }
                I::VectorThreeSame {
                    rd,
                    rn,
                    rm,
                    q,
                    size,
                    op,
                } if matches!(
                    op,
                    crate::arm64::VectorOperation::UnsignedMaxPairwise
                        | crate::arm64::VectorOperation::UnsignedMinPairwise
                        | crate::arm64::VectorOperation::AddPairwise
                ) =>
                {
                    // The pairwise form reads the concatenation of the two
                    // sources - the second source's lanes first, the first
                    // source's after them - and writes one lane per adjacent
                    // pair. Exact, not approximated: every output lane is one
                    // named input lane chosen by the manual's rule.
                    let lanes = usize::from(if q { 16 / size } else { 8 / size });
                    let right = memory.vector_register(rm as usize);
                    let left = memory.vector_register(rn as usize);
                    let pick = |index: usize| -> u64 {
                        if index < lanes {
                            let start = index * size as usize;
                            read_lane(&right[start..start + size as usize])
                        } else {
                            let start = (index - lanes) * size as usize;
                            read_lane(&left[start..start + size as usize])
                        }
                    };
                    let mut out = [0u8; 16];
                    for lane in 0..lanes {
                        let at = lane * size as usize;
                        let first = pick(lane * 2);
                        let second = pick(lane * 2 + 1);
                        let value = match op {
                            crate::arm64::VectorOperation::UnsignedMaxPairwise => first.max(second),
                            crate::arm64::VectorOperation::UnsignedMinPairwise => first.min(second),
                            // The sum wraps at the lane width, which is what the
                            // architecture says and what `write_lane` masks to.
                            _ => first.wrapping_add(second),
                        };
                        write_lane(&mut out[at..at + size as usize], value);
                    }
                    if !q {
                        out[8..].fill(0);
                    }
                    memory.set_vector_register(rd as usize, out);
                    next_pc
                }
                I::VectorExtract {
                    rd,
                    rn,
                    rm,
                    q,
                    imm4,
                } => {
                    let left = memory.vector_register(rn as usize);
                    let right = memory.vector_register(rm as usize);
                    let len = if q { 16 } else { 8 };
                    // The window is taken from the two sources laid end to end,
                    // low half first: that is the concatenation the manual
                    // defines, not the two 16-byte registers.
                    let mut window = [0u8; 32];
                    window[..len].copy_from_slice(&left[..len]);
                    window[len..2 * len].copy_from_slice(&right[..len]);
                    let start = usize::from(imm4);
                    let mut out = [0u8; 16];
                    out[..len].copy_from_slice(&window[start..start + len]);
                    memory.set_vector_register(rd as usize, out);
                    next_pc
                }
                I::VectorThreeSame {
                    rd,
                    rn,
                    rm,
                    q,
                    size,
                    op,
                } => {
                    let lanes = if q { 16 / size } else { 8 / size };
                    let left = memory.vector_register(rn as usize);
                    let right = memory.vector_register(rm as usize);
                    // BIT reads the destination as well as writing it.
                    let destination = memory.vector_register(rd as usize);
                    let mut out = [0u8; 16];
                    for lane in 0..lanes {
                        let start = (lane * size) as usize;
                        let end = start + size as usize;
                        let a = read_lane(&left[start..end]);
                        let b = read_lane(&right[start..end]);
                        let value = match op {
                            crate::arm64::VectorOperation::Eor => a ^ b,
                            crate::arm64::VectorOperation::Orr => a | b,
                            crate::arm64::VectorOperation::And => a & b,
                            crate::arm64::VectorOperation::Bic => a & !b,
                            // Handled by the arm above, which needs both halves
                            // of the concatenation; this one keeps the match
                            // exhaustive without giving it a second meaning.
                            crate::arm64::VectorOperation::UnsignedMaxPairwise
                            | crate::arm64::VectorOperation::UnsignedMinPairwise
                            | crate::arm64::VectorOperation::AddPairwise => {
                                unreachable!("the pairwise form has its own arm")
                            }
                            // `ORN` is `Vn | ~Vm`; the complement is taken at the
                            // lane width by `write_lane`'s mask.
                            crate::arm64::VectorOperation::Orn => a | !b,
                            crate::arm64::VectorOperation::Bit => {
                                let d = read_lane(&destination[start..end]);
                                (d & !b) | (a & b)
                            }
                            crate::arm64::VectorOperation::Add => a.wrapping_add(b),
                            crate::arm64::VectorOperation::Sub => a.wrapping_sub(b),
                            crate::arm64::VectorOperation::CompareEqual => {
                                if a == b {
                                    u64::MAX
                                } else {
                                    0
                                }
                            }
                            crate::arm64::VectorOperation::CompareGreaterEqualUnsigned => {
                                if a >= b { u64::MAX } else { 0 }
                            }
                            crate::arm64::VectorOperation::CompareGreaterUnsigned => {
                                if a > b {
                                    u64::MAX
                                } else {
                                    0
                                }
                            }
                            crate::arm64::VectorOperation::UnsignedMax => a.max(b),
                            crate::arm64::VectorOperation::UnsignedMin => a.min(b),
                            crate::arm64::VectorOperation::SignedSaturatingAdd => {
                                saturating_add(a, b, size, true)
                            }
                            crate::arm64::VectorOperation::UnsignedSaturatingAdd => {
                                saturating_add(a, b, size, false)
                            }
                            crate::arm64::VectorOperation::UnsignedSaturatingSub => {
                                saturating_sub(a, b, size)
                            }
                            crate::arm64::VectorOperation::UnsignedAbsoluteDifference => {
                                // The difference is taken in the lane's own width and
                                // the sign is thrown away, so the larger minus the
                                // smaller is the answer either way round.
                                let mask = if size == 8 {
                                    u64::MAX
                                } else {
                                    (1u64 << (u32::from(size) * 8)) - 1
                                };
                                if a >= b {
                                    (a - b) & mask
                                } else {
                                    (b - a) & mask
                                }
                            }
                            crate::arm64::VectorOperation::UnsignedShiftLeft => {
                                crate::translator::unsigned_saturating_shift(
                                    a,
                                    crate::arm64::sign_extend(b, u32::from(size) * 8),
                                    u32::from(size) * 8,
                                    false,
                                )
                            }
                            crate::arm64::VectorOperation::UnsignedRoundingShiftLeft => {
                                crate::translator::unsigned_saturating_shift(
                                    a,
                                    crate::arm64::sign_extend(b, u32::from(size) * 8),
                                    u32::from(size) * 8,
                                    true,
                                )
                            }
                            crate::arm64::VectorOperation::UnsignedHalvingSub => {
                                halving_sub(a, b, size)
                            }
                            crate::arm64::VectorOperation::SignedShiftLeft => {
                                shift_lane(a, b, size)
                            }
                        };
                        write_lane(&mut out[start..end], value);
                    }
                    if !q {
                        // The 64-bit form leaves the upper half of the register
                        // as it was.
                        let previous = memory.vector_register(rd as usize);
                        out[8..].copy_from_slice(&previous[8..]);
                    }
                    memory.set_vector_register(rd as usize, out);
                    next_pc
                }
                I::Adr { rd, immediate } => {
                    let address = self.guest_address.wrapping_add((pc as u64) * 4);
                    write_register(&mut registers, rd, address.wrapping_add(immediate as u64));
                    next_pc
                }
                I::Adrp { rd, immediate } => {
                    let address = self.guest_address.wrapping_add((pc as u64) * 4);
                    let page = address & !0xfff;
                    write_register(&mut registers, rd, page.wrapping_add(immediate as u64));
                    next_pc
                }
                I::Add { rd, rn, rm } => {
                    let left = read_register(&registers, rn);
                    let right = read_register(&registers, rm);
                    write_register(&mut registers, rd, left.wrapping_add(right));
                    next_pc
                }
                I::AddShifted {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                } => {
                    let left = read_register(&registers, rn);
                    let right = shift_value(read_register(&registers, rm), shift, amount);
                    write_register(&mut registers, rd, left.wrapping_add(right));
                    next_pc
                }
                I::Sub { rd, rn, rm } => {
                    let left = read_register(&registers, rn);
                    let right = read_register(&registers, rm);
                    write_register(&mut registers, rd, left.wrapping_sub(right));
                    next_pc
                }
                I::SubShifted {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                } => {
                    let left = read_register(&registers, rn);
                    let right = shift_value(read_register(&registers, rm), shift, amount);
                    write_register(&mut registers, rd, left.wrapping_sub(right));
                    next_pc
                }
                I::Adds {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                } => {
                    let left = read_register(&registers, rn);
                    let right = shift_value(read_register(&registers, rm), shift, amount);
                    let (result, flags) = add_flags(left, right);
                    nzcv = flags;
                    write_register(&mut registers, rd, result);
                    next_pc
                }
                I::Subs {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                } => {
                    let left = read_register(&registers, rn);
                    let right = shift_value(read_register(&registers, rm), shift, amount);
                    nzcv = compare(left, right);
                    write_register(&mut registers, rd, left.wrapping_sub(right));
                    next_pc
                }
                I::Adds32 {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                } => {
                    // The sum and the flags are both taken in 32 bits: a flag
                    // result computed on a 64-bit sum would carry out of bit 31
                    // into bit 32 and report a carry the architecture does not.
                    let left = (read_zero_register(&registers, rn) & 0xffff_ffff) as u32;
                    let right =
                        shift_value32(read_zero_register(&registers, rm), shift, amount) as u32;
                    let (result, flags) = add_flags32(left, right);
                    nzcv = flags;
                    write_register(&mut registers, rd, u64::from(result));
                    next_pc
                }
                I::Subs32 {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                } => {
                    let left = read_zero_register(&registers, rn) & 0xffff_ffff;
                    let right = shift_value32(read_zero_register(&registers, rm), shift, amount);
                    nzcv = compare32(left, right);
                    write_register(&mut registers, rd, left.wrapping_sub(right) & 0xffff_ffff);
                    next_pc
                }
                I::AndImmediate { rd, rn, immediate } => {
                    let left = read_register(&registers, rn);
                    write_register(&mut registers, rd, left & immediate);
                    next_pc
                }
                I::AndsShifted {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                    invert,
                    wide,
                } => {
                    let bits = if wide { 64u32 } else { 32 };
                    let left = read_zero_register(&registers, rn);
                    let right = read_zero_register(&registers, rm);
                    let (shifted, carry) = shift_with_carry(right, shift, amount, bits, nzcv.c);
                    let right = if invert { !shifted } else { shifted };
                    let result = if wide {
                        left & right
                    } else {
                        u64::from((left as u32) & (right as u32))
                    };
                    write_register(&mut registers, rd, result);
                    let sign = if wide { 1u64 << 63 } else { 1u64 << 31 };
                    nzcv = Nzcv {
                        n: result & sign != 0,
                        z: result == 0,
                        c: carry,
                        v: false,
                    };
                    next_pc
                }
                I::AndsImmediate {
                    rd,
                    rn,
                    immediate,
                    wide,
                } => {
                    let left = if wide {
                        read_register(&registers, rn)
                    } else {
                        u64::from(read_register(&registers, rn) as u32)
                    };
                    let result = if wide {
                        left & immediate
                    } else {
                        u64::from((left as u32) & (immediate as u32))
                    };
                    write_register(&mut registers, rd, result);
                    let sign = if wide { 1u64 << 63 } else { 1u64 << 31 };
                    nzcv = Nzcv {
                        n: result & sign != 0,
                        z: result == 0,
                        c: false,
                        v: false,
                    };
                    next_pc
                }
                I::OrrImmediate { rd, rn, immediate } => {
                    let left = read_register(&registers, rn);
                    write_register(&mut registers, rd, left | immediate);
                    next_pc
                }
                I::EorImmediate { rd, rn, immediate } => {
                    let left = read_register(&registers, rn);
                    write_register(&mut registers, rd, left ^ immediate);
                    next_pc
                }
                I::AndImmediate32 { rd, rn, immediate } => {
                    let left = read_register(&registers, rn) as u32;
                    write_register(&mut registers, rd, u64::from(left & immediate));
                    next_pc
                }
                I::OrrImmediate32 { rd, rn, immediate } => {
                    let left = read_register(&registers, rn) as u32;
                    write_register(&mut registers, rd, u64::from(left | immediate));
                    next_pc
                }
                I::EorImmediate32 { rd, rn, immediate } => {
                    let left = read_register(&registers, rn) as u32;
                    write_register(&mut registers, rd, u64::from(left ^ immediate));
                    next_pc
                }

                I::AddImmediate { rd, rn, immediate } => {
                    let left = read_sp_register(&registers, sp, rn);
                    write_sp_register(&mut registers, &mut sp, rd, left.wrapping_add(immediate));
                    next_pc
                }
                I::SubImmediate { rd, rn, immediate } => {
                    let left = read_sp_register(&registers, sp, rn);
                    write_sp_register(&mut registers, &mut sp, rd, left.wrapping_sub(immediate));
                    next_pc
                }
                I::AddImmediate32 { rd, rn, immediate } => {
                    let left = read_zero_register(&registers, rn);
                    let sum = left.wrapping_add(immediate) & 0xffff_ffff;
                    write_register(&mut registers, rd, sum);
                    next_pc
                }
                I::AddsImmediate32 { rd, rn, immediate } => {
                    // Rn of the add/subtract immediate form is WSP when it
                    // reads 31; the 32-bit form takes its low half.
                    let left = read_sp_register(&registers, sp, rn) as u32;
                    let (result, flags) = add_flags32(left, immediate as u32);
                    nzcv = flags;
                    write_register(&mut registers, rd, u64::from(result));
                    next_pc
                }
                I::SubsImmediate32 { rd, rn, immediate } => {
                    let left = read_sp_register(&registers, sp, rn);
                    nzcv = compare32(left, immediate);
                    write_register(
                        &mut registers,
                        rd,
                        left.wrapping_sub(immediate) & 0xffff_ffff,
                    );
                    next_pc
                }

                I::SubImmediate32 { rd, rn, immediate } => {
                    let left = read_zero_register(&registers, rn);
                    let difference = left.wrapping_sub(immediate) & 0xffff_ffff;
                    write_register(&mut registers, rd, difference);
                    next_pc
                }
                I::AddsImmediate { rd, rn, immediate } => {
                    let left = read_register(&registers, rn);
                    let (result, flags) = add_flags(left, immediate);
                    nzcv = flags;
                    write_register(&mut registers, rd, result);
                    next_pc
                }
                I::SubsImmediate { rd, rn, immediate } => {
                    let left = read_register(&registers, rn);
                    nzcv = compare(left, immediate);
                    write_register(&mut registers, rd, left.wrapping_sub(immediate));
                    next_pc
                }
                I::MultiplyAdd { rd, rn, rm, ra } => {
                    let addend = read_zero_register(&registers, ra);
                    let product =
                        read_register(&registers, rn).wrapping_mul(read_register(&registers, rm));
                    write_register(&mut registers, rd, addend.wrapping_add(product));
                    next_pc
                }
                I::MultiplyAdd32 { rd, rn, rm, ra } => {
                    let addend = read_zero_register(&registers, ra) as u32;
                    let product = (read_register(&registers, rn) as u32)
                        .wrapping_mul(read_register(&registers, rm) as u32);
                    write_register(&mut registers, rd, u64::from(addend.wrapping_add(product)));
                    next_pc
                }
                I::MultiplySub { rd, rn, rm, ra } => {
                    let addend = read_zero_register(&registers, ra);
                    let product =
                        read_register(&registers, rn).wrapping_mul(read_register(&registers, rm));
                    write_register(&mut registers, rd, addend.wrapping_sub(product));
                    next_pc
                }
                I::MultiplySub32 { rd, rn, rm, ra } => {
                    let addend = read_zero_register(&registers, ra) as u32;
                    let product = (read_register(&registers, rn) as u32)
                        .wrapping_mul(read_register(&registers, rm) as u32);
                    write_register(&mut registers, rd, u64::from(addend.wrapping_sub(product)));
                    next_pc
                }
                I::OneSource {
                    rd,
                    rn,
                    operation,
                    wide,
                } => {
                    let value = read_zero_register(&registers, rn);
                    write_register(&mut registers, rd, one_source_value(operation, value, wide));
                    next_pc
                }
                I::MultiplyHighUnsigned { rd, rn, rm } => {
                    let product = u128::from(read_register(&registers, rn))
                        * u128::from(read_register(&registers, rm));
                    write_register(&mut registers, rd, (product >> 64) as u64);
                    next_pc
                }
                I::MultiplyHighSigned { rd, rn, rm } => {
                    // The signed product, in a 128-bit container so the shift
                    // takes the high half with the sign extended: a negative
                    // pair answers a high half of all ones, which the unsigned
                    // form would answer as a large positive number.
                    let product = i128::from(read_register(&registers, rn) as i64)
                        * i128::from(read_register(&registers, rm) as i64);
                    write_register(&mut registers, rd, (product >> 64) as u64);
                    next_pc
                }
                I::Extract { rd, rn, rm, lsb } => {
                    // Xn is the high half and Xm the low half: the result is
                    // (Xm >> lsb) | (Xn << (64 - lsb)). These two were the other
                    // way round, and so was the lowering, which is why the
                    // differential could not see it either.
                    let low = read_register(&registers, rm);
                    let high = read_register(&registers, rn);
                    // A shift of 64 is not a shift, so the zero case is its
                    // own branch rather than a wrapping shift.
                    let value = if lsb == 0 {
                        low
                    } else {
                        (low >> lsb) | (high << (64 - lsb))
                    };
                    write_register(&mut registers, rd, value);
                    next_pc
                }
                I::Extract32 { rd, rn, rm, lsb } => {
                    let low = read_register(&registers, rm) as u32;
                    let high = read_register(&registers, rn) as u32;
                    let value = if lsb == 0 {
                        low
                    } else {
                        (low >> lsb) | (high << (32 - lsb))
                    };
                    write_register(&mut registers, rd, u64::from(value));
                    next_pc
                }
                I::MovZero { rd } => {
                    write_register(&mut registers, rd, 0);
                    next_pc
                }
                I::MovRegister { rd, rm } => {
                    let value = read_register(&registers, rm);
                    write_register(&mut registers, rd, value);
                    next_pc
                }
                I::ReadSystemRegister { rd, register } => {
                    write_register(&mut registers, rd, register.value());
                    next_pc
                }
                I::MovImmediate { rd, immediate } => {
                    write_register(&mut registers, rd, immediate);
                    next_pc
                }
                I::MovImmediate32 { rd, immediate } => {
                    write_register(&mut registers, rd, immediate);
                    next_pc
                }
                I::MovKeep32 {
                    rd,
                    immediate,
                    shift,
                } => {
                    let mask = 0xffffu64 << shift;
                    let value = read_register(&registers, rd) & 0xffff_ffff;
                    write_register(&mut registers, rd, (value & !mask) | (immediate << shift));
                    next_pc
                }
                I::MovKeep {
                    rd,
                    immediate,
                    shift,
                } => {
                    let mask = 0xffffu64 << shift;
                    let value = read_register(&registers, rd);
                    write_register(&mut registers, rd, (value & !mask) | (immediate << shift));
                    next_pc
                }
                I::And {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                    invert,
                } => {
                    let shifted = shift_value(read_register(&registers, rm), shift, amount);
                    let right = if invert { !shifted } else { shifted };
                    let left = read_zero_register(&registers, rn);
                    write_register(&mut registers, rd, left & right);
                    next_pc
                }
                I::Orr {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                    invert,
                } => {
                    let shifted = shift_value(read_register(&registers, rm), shift, amount);
                    let right = if invert { !shifted } else { shifted };
                    let left = read_zero_register(&registers, rn);
                    write_register(&mut registers, rd, left | right);
                    next_pc
                }
                I::Eor {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                    invert,
                } => {
                    let shifted = shift_value(read_register(&registers, rm), shift, amount);
                    let right = if invert { !shifted } else { shifted };
                    let left = read_zero_register(&registers, rn);
                    write_register(&mut registers, rd, left ^ right);
                    next_pc
                }
                I::AddShifted32 {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                } => {
                    let left = read_zero_register(&registers, rn) & 0xffff_ffff;
                    let right = shift_value32(read_zero_register(&registers, rm), shift, amount);
                    write_register(&mut registers, rd, left.wrapping_add(right) & 0xffff_ffff);
                    next_pc
                }
                I::SubShifted32 {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                } => {
                    let left = read_zero_register(&registers, rn) & 0xffff_ffff;
                    let right = shift_value32(read_zero_register(&registers, rm), shift, amount);
                    write_register(&mut registers, rd, left.wrapping_sub(right) & 0xffff_ffff);
                    next_pc
                }
                I::And32 {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                    invert,
                } => {
                    let left = read_zero_register(&registers, rn) & 0xffff_ffff;
                    let shifted = shift_value32(read_zero_register(&registers, rm), shift, amount);
                    let right = if invert {
                        !shifted & 0xffff_ffff
                    } else {
                        shifted
                    };
                    write_register(&mut registers, rd, left & right);
                    next_pc
                }
                I::Orr32 {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                    invert,
                } => {
                    let left = read_zero_register(&registers, rn) & 0xffff_ffff;
                    let shifted = shift_value32(read_zero_register(&registers, rm), shift, amount);
                    let right = if invert {
                        !shifted & 0xffff_ffff
                    } else {
                        shifted
                    };
                    write_register(&mut registers, rd, left | right);
                    next_pc
                }
                I::Eor32 {
                    rd,
                    rn,
                    rm,
                    shift,
                    amount,
                    invert,
                } => {
                    let left = read_zero_register(&registers, rn) & 0xffff_ffff;
                    let shifted = shift_value32(read_zero_register(&registers, rm), shift, amount);
                    let right = if invert {
                        !shifted & 0xffff_ffff
                    } else {
                        shifted
                    };
                    write_register(&mut registers, rd, left ^ right);
                    next_pc
                }
                I::MovRegister32 { rd, rm } => {
                    let value = read_zero_register(&registers, rm) & 0xffff_ffff;
                    write_register(&mut registers, rd, value);
                    next_pc
                }

                I::ConditionalSelect {
                    rd,
                    rn,
                    rm,
                    condition,
                    op,
                } => {
                    let left = read_zero_register(&registers, rn);
                    let right = read_zero_register(&registers, rm);
                    let value = select_value(op, left, right, condition_holds(nzcv, condition));
                    write_register(&mut registers, rd, value);
                    next_pc
                }
                I::ConditionalSelect32 {
                    rd,
                    rn,
                    rm,
                    condition,
                    op,
                } => {
                    let left = read_zero_register(&registers, rn) & 0xffff_ffff;
                    let right = read_zero_register(&registers, rm) & 0xffff_ffff;
                    let value = select_value(op, left, right, condition_holds(nzcv, condition));
                    write_register(&mut registers, rd, value & 0xffff_ffff);
                    next_pc
                }
                I::CompareRegister32 {
                    rn,
                    rm,
                    shift,
                    amount,
                } => {
                    let left = read_zero_register(&registers, rn) & 0xffff_ffff;
                    let right = shift_value32(read_zero_register(&registers, rm), shift, amount);
                    nzcv = compare32(left, right);
                    next_pc
                }
                I::Lsl { rd, rn, amount } => {
                    let value = read_register(&registers, rn).wrapping_shl(u32::from(amount));
                    write_register(&mut registers, rd, value);
                    next_pc
                }
                I::VariableShift {
                    rd,
                    rn,
                    rm,
                    op,
                    wide,
                } => {
                    // The count is the register's low bits, mod the width: five
                    // bits at 32, six at 64. A count of zero leaves the value
                    // untouched at every width.
                    let bits = if wide { 64u32 } else { 32 };
                    let raw = read_register(&registers, rm);
                    let amount = if wide {
                        (raw & 63) as u32
                    } else {
                        (raw & 31) as u32
                    };
                    let source = read_register(&registers, rn);
                    let source = if wide {
                        source
                    } else {
                        source & u64::from(u32::MAX)
                    };
                    let value = match op {
                        crate::arm64::Shift::Lsl => {
                            if wide {
                                source.wrapping_shl(amount)
                            } else {
                                u64::from((source as u32).wrapping_shl(amount))
                            }
                        }
                        crate::arm64::Shift::Lsr => {
                            if wide {
                                source.wrapping_shr(amount)
                            } else {
                                u64::from((source as u32).wrapping_shr(amount))
                            }
                        }
                        crate::arm64::Shift::Asr => {
                            if wide {
                                ((source as i64) >> amount) as u64
                            } else {
                                u64::from(((source as u32 as i32) >> amount) as u32)
                            }
                        }
                        crate::arm64::Shift::Ror => {
                            if wide {
                                source.rotate_right(amount)
                            } else {
                                u64::from((source as u32).rotate_right(amount))
                            }
                        }
                    };
                    let _ = bits;
                    write_register(&mut registers, rd, value);
                    next_pc
                }
                I::Divide {
                    rd,
                    rn,
                    rm,
                    signed,
                    wide,
                } => {
                    let dividend = read_register(&registers, rn);
                    let divisor = read_register(&registers, rm);
                    // A zero divisor answers zero in both forms, and the signed
                    // form answers the dividend for MIN / -1: the quotient is
                    // out of range, and the architecture returns the dividend
                    // rather than trapping.
                    let value = if wide {
                        if divisor == 0 {
                            0
                        } else if signed {
                            let left = dividend as i64;
                            let right = divisor as i64;
                            if left == i64::MIN && right == -1 {
                                left as u64
                            } else {
                                (left / right) as u64
                            }
                        } else {
                            dividend / divisor
                        }
                    } else {
                        let dividend = dividend & u64::from(u32::MAX);
                        let divisor = divisor & u64::from(u32::MAX);
                        if divisor == 0 {
                            0
                        } else if signed {
                            let left = dividend as u32 as i32;
                            let right = divisor as u32 as i32;
                            if left == i32::MIN && right == -1 {
                                u64::from(left as u32)
                            } else {
                                u64::from((left / right) as u32)
                            }
                        } else {
                            u64::from((dividend as u32) / (divisor as u32))
                        }
                    };
                    write_register(&mut registers, rd, value);
                    next_pc
                }
                I::Lsr { rd, rn, amount } => {
                    let value = read_register(&registers, rn).wrapping_shr(u32::from(amount));
                    write_register(&mut registers, rd, value);
                    next_pc
                }
                I::Asr { rd, rn, amount } => {
                    let value = ((read_register(&registers, rn) as i64) >> amount) as u64;
                    write_register(&mut registers, rd, value);
                    next_pc
                }
                I::CompareRegister { rn, rm } => {
                    nzcv = compare(
                        read_register(&registers, rn),
                        read_zero_register(&registers, rm),
                    );
                    next_pc
                }
                I::CompareImmediate {
                    rn,
                    immediate,
                    operation,
                } => {
                    // `cmp sp, #imm` compares against the stack pointer: a
                    // field of 31 in this form is SP, not the zero register.
                    let left = read_sp_register(&registers, sp, rn);
                    nzcv = compare_operation(left, immediate, operation);
                    next_pc
                }
                I::CompareImmediate32 {
                    rn,
                    immediate,
                    operation,
                } => {
                    let left = read_sp_register(&registers, sp, rn) as u32;
                    nzcv = compare_operation32(u64::from(left), immediate, operation);
                    next_pc
                }
                I::Branch { displacement } => self.target_pc(pc, displacement)?,
                // A branch through a register is executable only when the
                // register holds an address inside this body; anything else is
                // an address the engine has not resolved, which is refused by
                // name rather than executed.
                I::BranchRegister { rn } => {
                    let target = read_register(&registers, rn);
                    self.register_target_pc(target, "BR", rn)?
                }
                I::BranchLinkRegister { rn } => {
                    let target = read_register(&registers, rn);
                    let return_address = self.guest_address + (pc as u64) * 4 + 4;
                    write_register(&mut registers, 30, return_address);
                    self.register_target_pc(target, "BLR", rn)?
                }
                I::BranchCondition {
                    condition,
                    displacement,
                } => {
                    if condition_holds(nzcv, condition) {
                        self.target_pc(pc, displacement)?
                    } else {
                        next_pc
                    }
                }
                I::CompareBranch {
                    rt,
                    nonzero,
                    displacement,
                } => {
                    let is_nonzero = read_zero_register(&registers, rt) != 0;
                    if is_nonzero == nonzero {
                        self.target_pc(pc, displacement)?
                    } else {
                        next_pc
                    }
                }
                I::CompareBranch32 {
                    rt,
                    nonzero,
                    displacement,
                } => {
                    let is_nonzero = (read_zero_register(&registers, rt) as u32) != 0;
                    if is_nonzero == nonzero {
                        self.target_pc(pc, displacement)?
                    } else {
                        next_pc
                    }
                }
                I::TestBitBranch {
                    rt,
                    bit,
                    nonzero,
                    displacement,
                } => {
                    let bit_set = (read_zero_register(&registers, rt) >> bit) & 1 != 0;
                    if bit_set == nonzero {
                        self.target_pc(pc, displacement)?
                    } else {
                        next_pc
                    }
                }
                I::BranchLink { displacement } => {
                    // The return address is the instruction after the call, so
                    // it is this instruction's address plus four. Asking for the
                    // address of `next_pc` would name the first instruction of
                    // whatever body happens to follow when the call is the last
                    // instruction of its own body.
                    let return_address = match self.address_of(pc) {
                        Some(address) => address + 4,
                        None => (next_pc as u64) * 4,
                    };
                    write_register(&mut registers, 30, return_address);
                    self.target_pc(pc, displacement)?
                }
                I::Load { rt, rn, offset } => {
                    let address = effective_address(&registers, sp, rn, offset)?;
                    let value = memory.read_u64(address)?;
                    write_register(&mut registers, rt, value);
                    next_pc
                }
                I::Store { rt, rn, offset } => {
                    let address = effective_address(&registers, sp, rn, offset)?;
                    memory.write_u64(address, read_zero_register(&registers, rt))?;
                    next_pc
                }
                I::LoadSized {
                    rt,
                    rn,
                    offset,
                    width,
                    signed,
                } => {
                    let address = effective_address(&registers, sp, rn, offset)?;
                    let loaded = memory.read_width(address, u64::from(width))?;
                    // A sign-extending load fills the destination from the
                    // loaded value's own top bit; a plain one leaves it
                    // zero-extended, which is what `read_width` returns.
                    let value = if signed {
                        let shift = 64 - u32::from(width) * 8;
                        (((loaded << shift) as i64) >> shift) as u64
                    } else {
                        loaded
                    };
                    write_register(&mut registers, rt, value);
                    next_pc
                }
                I::StoreSized {
                    rt,
                    rn,
                    offset,
                    width,
                } => {
                    let address = effective_address(&registers, sp, rn, offset)?;
                    let value = read_zero_register(&registers, rt);
                    memory.write_width(address, u64::from(width), value)?;
                    next_pc
                }
                I::LoadStoreRegisterOffset {
                    rt,
                    rn,
                    rm,
                    width,
                    extend,
                    scale,
                    load,
                    signed,
                    narrow,
                    post_index,
                } => {
                    let base = if rn == 31 { sp } else { registers[rn as usize] };
                    let index = if rm == 31 { 0 } else { registers[rm as usize] };
                    let index = match extend {
                        crate::arm64::IndexExtend::Lsl | crate::arm64::IndexExtend::Sxtx => index,
                        crate::arm64::IndexExtend::Uxtw => index & 0xffff_ffff,
                        crate::arm64::IndexExtend::Sxtw => (index as u32 as i32 as i64) as u64,
                    };
                    let shift = if scale { width.trailing_zeros() } else { 0 };
                    let indexed = base.wrapping_add(index.wrapping_shl(shift));
                    // A post-index access happens at the base; the base then
                    // moves to the indexed address.
                    let address = if post_index { base } else { indexed };
                    if load {
                        let mut value = memory.read_width(address, u64::from(width))?;
                        if signed {
                            let bits = u32::from(width) * 8;
                            value = if narrow {
                                // A write to a W register: sign-extend within
                                // 32 bits and zero the upper half.
                                let shifted = (value as u32) << (32 - bits);
                                u64::from((shifted as i32 >> (32 - bits)) as u32)
                            } else {
                                (((value << (64 - bits)) as i64) >> (64 - bits)) as u64
                            };
                        }
                        write_register(&mut registers, rt, value);
                    } else {
                        let value = read_zero_register(&registers, rt);
                        memory.write_width(address, u64::from(width), value)?;
                    }
                    if post_index {
                        write_sp_register(&mut registers, &mut sp, rn, indexed);
                    }
                    next_pc
                }
                I::LoadStoreIndexed {
                    rt,
                    rn,
                    offset,
                    load,
                    mode,
                    width,
                    signed,
                } => {
                    let base = read_sp_register(&registers, sp, rn);
                    let indexed = add_signed(base, offset)?;
                    let address = match mode {
                        AddressMode::Offset => indexed,
                        AddressMode::PreIndex => {
                            write_sp_register(&mut registers, &mut sp, rn, indexed);
                            indexed
                        }
                        AddressMode::PostIndex => base,
                    };
                    if load {
                        let mut value = memory.read_width(address, u64::from(width))?;
                        if signed {
                            let bits = u32::from(width) * 8;
                            value = ((value << (64 - bits)) as i64 >> (64 - bits)) as u64;
                        }
                        write_register(&mut registers, rt, value);
                    } else {
                        memory.write_width(
                            address,
                            u64::from(width),
                            read_zero_register(&registers, rt),
                        )?;
                    }
                    if mode == AddressMode::PostIndex {
                        write_sp_register(&mut registers, &mut sp, rn, indexed);
                    }
                    next_pc
                }
                I::LoadStorePairSigned {
                    rt,
                    rt2,
                    rn,
                    offset,
                    mode,
                } => {
                    let original_base = read_sp_register(&registers, sp, rn);
                    let indexed = add_signed(original_base, offset)?;
                    let address = match mode {
                        AddressMode::Offset => indexed,
                        AddressMode::PreIndex => {
                            write_sp_register(&mut registers, &mut sp, rn, indexed);
                            indexed
                        }
                        AddressMode::PostIndex => original_base,
                    };
                    let second_address = address
                        .checked_add(4)
                        .ok_or(TranslationError::MemoryOutOfBounds { address, width: 8 })?;
                    // Four bytes each, sign-extended: `-1` loaded as a word is all
                    // ones in the 64-bit register, not `0x0000_0000_ffff_ffff`.
                    let first = memory.read_width(address, 4)? as u32 as i32 as i64 as u64;
                    let second = memory.read_width(second_address, 4)? as u32 as i32 as i64 as u64;
                    write_register(&mut registers, rt, first);
                    write_register(&mut registers, rt2, second);
                    next_pc
                }
                I::LoadStorePair {
                    rt,
                    rt2,
                    rn,
                    offset,
                    load,
                    mode,
                    width,
                } => {
                    let original_base = read_sp_register(&registers, sp, rn);
                    let indexed = add_signed(original_base, offset)?;
                    let address = match mode {
                        AddressMode::Offset => indexed,
                        AddressMode::PreIndex => {
                            write_sp_register(&mut registers, &mut sp, rn, indexed);
                            indexed
                        }
                        AddressMode::PostIndex => original_base,
                    };
                    let second_address = address
                        .checked_add(u64::from(width))
                        .ok_or(TranslationError::MemoryOutOfBounds { address, width: 16 })?;
                    if load {
                        let first = memory.read_width(address, u64::from(width))?;
                        let second = memory.read_width(second_address, u64::from(width))?;
                        write_register(&mut registers, rt, first);
                        write_register(&mut registers, rt2, second);
                    } else {
                        let first = read_zero_register(&registers, rt);
                        let second = read_zero_register(&registers, rt2);
                        // Both accesses are bounds-checked before either is
                        // written, so a pair that straddles the end of a region
                        // leaves memory untouched rather than half written.
                        memory.read_width(second_address, u64::from(width))?;
                        memory.write_width(address, u64::from(width), first)?;
                        memory.write_width(second_address, u64::from(width), second)?;
                    }
                    if mode == AddressMode::PostIndex {
                        write_sp_register(&mut registers, &mut sp, rn, indexed);
                    }
                    next_pc
                }
                I::Return => {
                    let link = registers[30];
                    // Two ways to say "this body is finished", and both are the
                    // caller's convention rather than the body's: zero is this
                    // model's own entry value, and `HOST_FRAME` is what a chain
                    // root hands a body. The reference executor runs one body
                    // with no chain, so it ends at either; the dispatcher is the
                    // one place that must not confuse them.
                    if link == 0 || link == crate::HOST_FRAME {
                        return Ok(ExecutionStop::Returned(ExecutionState {
                            result: registers[0],
                            registers,
                            sp,
                            flags: nzcv,
                        }));
                    }
                    match &self.unit_return_addresses {
                        Some(addresses) => {
                            // In a unit a return is legal only to the
                            // instruction after a call. Anything else is the
                            // same refusal the translator gives: a mid-body
                            // address is not a return address.
                            if addresses.binary_search(&link).is_err() {
                                return Err(TranslationError::InvalidBranchTarget {
                                    target: link as i64,
                                });
                            }
                            self.pc_of(link)
                                .ok_or(TranslationError::InvalidBranchTarget {
                                    target: link as i64,
                                })?
                        }
                        None => branch_target(
                            pc,
                            (link as i64) - (pc as i64) * 4,
                            self.instructions.len(),
                        )?,
                    }
                }
            };
        }
        Ok(ExecutionStop::BudgetExhausted(ExecutionState {
            result: registers[0],
            registers,
            sp,
            flags: nzcv,
        }))
    }
}

fn branch_displacement(instruction: I) -> Option<i64> {
    match instruction {
        I::Branch { displacement }
        | I::BranchCondition { displacement, .. }
        | I::CompareBranch { displacement, .. }
        | I::TestBitBranch { displacement, .. }
        | I::CompareBranch32 { displacement, .. }
        | I::BranchLink { displacement } => Some(displacement),
        _ => None,
    }
}

fn validate_target(
    instruction_index: usize,
    displacement: i64,
    instruction_count: usize,
) -> Result<(), TranslationError> {
    let target = (instruction_index as i64)
        .checked_mul(4)
        .and_then(|pc| pc.checked_add(displacement))
        .ok_or(TranslationError::InvalidBranchTarget {
            target: displacement,
        })?;
    if target < 0 || target % 4 != 0 || target >= (instruction_count as i64) * 4 {
        return Err(TranslationError::InvalidBranchTarget { target });
    }
    Ok(())
}

fn branch_target(
    current_pc: usize,
    displacement: i64,
    instruction_count: usize,
) -> Result<usize, TranslationError> {
    validate_target(current_pc, displacement, instruction_count)?;
    let target = (current_pc as i64) * 4 + displacement;
    Ok((target / 4) as usize)
}

fn read_register(registers: &[u64; 31], register: u8) -> u64 {
    registers.get(usize::from(register)).copied().unwrap_or(0)
}

/// The data-processing (1 source) operations, each worked from the
/// architecture's own definition rather than from the translator's lowering, so
/// the two backends can disagree and be caught.
///
/// The width is the register's: a 32-bit form works on the low 32 bits and
/// leaves the upper half zero, which is what `write_register` below stores.
fn one_source_value(operation: OneSourceOperation, value: u64, wide: bool) -> u64 {
    let value = if wide { value } else { u64::from(value as u32) };
    match operation {
        OneSourceOperation::ReverseBits => {
            if wide {
                value.reverse_bits()
            } else {
                u64::from((value as u32).reverse_bits())
            }
        }
        OneSourceOperation::ReverseBytesInHalfwords => {
            // Each halfword keeps its place and reverses its two bytes.
            let mut result = 0u64;
            for index in 0..(if wide { 4 } else { 2 }) {
                let halfword = (value >> (16 * index)) & 0xffff;
                let reversed = ((halfword & 0x00ff) << 8) | ((halfword & 0xff00) >> 8);
                result |= reversed << (16 * index);
            }
            result
        }
        OneSourceOperation::ReverseBytesInWords => {
            // 64-bit only: each 32-bit word keeps its place and reverses its
            // four bytes.
            let low = u64::from((value as u32).swap_bytes());
            let high = u64::from(((value >> 32) as u32).swap_bytes());
            (high << 32) | low
        }
        OneSourceOperation::ReverseBytes => {
            if wide {
                value.swap_bytes()
            } else {
                u64::from((value as u32).swap_bytes())
            }
        }
        OneSourceOperation::CountLeadingZeros => {
            if wide {
                u64::from(value.leading_zeros())
            } else {
                u64::from((value as u32).leading_zeros())
            }
        }
        OneSourceOperation::CountLeadingSignBits => {
            // The bits after the sign bit that equal it. Exclusive-oring the
            // value with its arithmetic shift leaves a one at the first bit
            // that differs from the sign bit, so the leading zero count of that
            // is one more than the answer, and the sign bit itself is not
            // counted: zero has a width-1 answer, and all ones has the same.
            let shifted = if wide {
                ((value as i64) >> 1) as u64
            } else {
                u64::from(((value as u32 as i32) >> 1) as u32)
            };
            let differing = value ^ shifted;
            let zeros = if wide {
                u64::from(differing.leading_zeros())
            } else {
                u64::from((differing as u32).leading_zeros())
            };
            zeros - 1
        }
    }
}

fn read_zero_register(registers: &[u64; 31], register: u8) -> u64 {
    if register == 31 {
        0
    } else {
        read_register(registers, register)
    }
}

/// One lane of a vector register as an unsigned value.
pub(crate) fn read_lane(bytes: &[u8]) -> u64 {
    let mut value = 0u64;
    for (index, byte) in bytes.iter().enumerate() {
        value |= u64::from(*byte) << (8 * index);
    }
    value
}

/// Write one lane back, low byte first.
pub(crate) fn write_lane(bytes: &mut [u8], value: u64) {
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = (value >> (8 * index)) as u8;
    }
}

/// Element-wise saturating addition at `size` bytes, signed or unsigned.
/// Unsigned halving subtract: the difference of two unsigned lane values, taken
/// as a signed value and shifted right arithmetically.
///
/// The intermediate is one bit wider than the lane and the shift rounds toward
/// negative infinity, so `a < b` with an odd difference lands one below zero:
/// `0 - 1 >> 1` is `-1`, not `0`. A logical shift on the wrapped difference gives
/// a large positive number there, which is the case the test exists for.
fn halving_sub(a: u64, b: u64, size: u8) -> u64 {
    let mask = if size == 8 {
        u64::MAX
    } else {
        (1u64 << (u32::from(size) * 8)) - 1
    };
    let difference = a as i64 - b as i64;
    ((difference >> 1) as u64) & mask
}

/// Unsigned saturating subtraction, in the lane's own width.
fn saturating_sub(a: u64, b: u64, size: u8) -> u64 {
    let mask = if size == 8 {
        u64::MAX
    } else {
        (1u64 << (u32::from(size) * 8)) - 1
    };
    a.saturating_sub(b) & mask
}

fn saturating_add(a: u64, b: u64, size: u8, signed: bool) -> u64 {
    let bits = u32::from(size) * 8;
    if signed {
        let shift = 64 - bits;
        let a = ((a << shift) as i64) >> shift;
        let b = ((b << shift) as i64) >> shift;
        let max = (1i64 << (bits - 1)) - 1;
        let min = -(1i64 << (bits - 1));
        a.saturating_add(b).clamp(min, max) as u64
    } else {
        let max = if bits == 64 {
            u64::MAX
        } else {
            (1u64 << bits) - 1
        };
        a.saturating_add(b).min(max)
    }
}

/// `SSHL`: shift each element left by the low byte of the other, right when
/// that byte is negative.
fn shift_lane(a: u64, b: u64, size: u8) -> u64 {
    let bits = u32::from(size) * 8;
    let shift = (b as i8) as i32;
    let mask = if bits == 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    };
    if shift >= 0 {
        let shift = shift as u32;
        if shift >= bits {
            0
        } else {
            (a << shift) & mask
        }
    } else {
        let shift = (-shift) as u32;
        if shift >= bits { 0 } else { a >> shift }
    }
}
/// Sixteen guest bytes, low half first, as one vector register's worth.
fn read_sixteen(memory: &GuestMemory, address: u64) -> Result<[u8; 16], crate::TranslationError> {
    let low = memory.read_width(address, 8)?;
    let high = memory.read_width(address.wrapping_add(8), 8)?;
    let mut value = [0u8; 16];
    value[..8].copy_from_slice(&low.to_le_bytes());
    value[8..].copy_from_slice(&high.to_le_bytes());
    Ok(value)
}

fn read_sp_register(registers: &[u64; 31], sp: u64, register: u8) -> u64 {
    if register == 31 {
        sp
    } else {
        read_register(registers, register)
    }
}

fn write_register(registers: &mut [u64; 31], register: u8, value: u64) {
    if register < 31 {
        registers[usize::from(register)] = value;
    }
}

fn write_sp_register(registers: &mut [u64; 31], sp: &mut u64, register: u8, value: u64) {
    if register == 31 {
        *sp = value;
    } else {
        write_register(registers, register, value);
    }
}

fn shift_value(value: u64, shift: Shift, amount: u8) -> u64 {
    match shift {
        Shift::Lsl => value.wrapping_shl(u32::from(amount)),
        Shift::Lsr => value.wrapping_shr(u32::from(amount)),
        Shift::Asr => ((value as i64) >> amount) as u64,
        // A rotate is not an operand shift; the variable form is the only place
        // it appears and it is handled where it is decoded.
        Shift::Ror => value.rotate_right(u32::from(amount)),
    }
}

/// Shift an operand and report the bit the shifter carries out.
///
/// The carry is the bit the architecture names, which is not always the last
/// bit shifted out: `LSL #n` carries out bit `bits - n`, `LSR #n` carries out
/// bit `n - 1`, `ASR #n` carries out the sign bit, and a shift of zero leaves
/// the carry unchanged rather than clearing it.
fn shift_with_carry(
    value: u64,
    shift: Shift,
    amount: u8,
    bits: u32,
    carry_in: bool,
) -> (u64, bool) {
    let amount = u32::from(amount);
    if amount == 0 {
        return (value, carry_in);
    }
    let mask = if bits == 64 {
        u64::MAX
    } else {
        u64::from(u32::MAX)
    };
    let value = value & mask;
    // The last bit shifted out, which is what the carry takes. Arm's own pseudocode is the
    // source, not this repository: `ASR_C(x, shift)` sign-extends the value by `shift` bits
    // and returns `carry_out = extended_x<shift-1>`, which is bit `amount - 1` of the source.
    // This was `bits - 1`, the sign bit, which agrees with `amount - 1` only for a shift of
    // one and was wrong for every other amount.
    let carry_bit = match shift {
        Shift::Lsl => bits - amount,
        Shift::Lsr => amount - 1,
        Shift::Asr => amount - 1,
        Shift::Ror => amount - 1,
    };
    let carry = (value >> carry_bit) & 1 != 0;
    let shifted = if bits == 64 {
        shift_value(value, shift, amount as u8)
    } else {
        shift_value32(value, shift, amount as u8)
    };
    (shifted & mask, carry)
}

/// Shift a 32-bit guest value; the result stays zero-extended in the low word.
fn shift_value32(value: u64, shift: Shift, amount: u8) -> u64 {
    let value = value & 0xffff_ffff;
    let shifted = match shift {
        Shift::Lsl => value.wrapping_shl(u32::from(amount)),
        Shift::Lsr => value.wrapping_shr(u32::from(amount)),
        Shift::Asr => u64::from(((value as u32) as i32 >> amount) as u32),
        Shift::Ror => u64::from((value as u32).rotate_right(u32::from(amount))),
    };
    shifted & 0xffff_ffff
}

fn compare(left: u64, right: u64) -> Nzcv {
    let result = left.wrapping_sub(right);
    let sign = 1u64 << 63;
    Nzcv {
        n: result & sign != 0,
        z: result == 0,
        c: left >= right,
        v: (left ^ right) & (left ^ result) & sign != 0,
    }
}

/// The flags of `left + right` or `left - right`, which is what a compare
/// encoded as `ADDS` or `SUBS` sets.
fn compare_operation(left: u64, right: u64, operation: CompareOperation) -> Nzcv {
    match operation {
        CompareOperation::Subtract => compare(left, right),
        CompareOperation::Add => {
            let result = left.wrapping_add(right);
            let sign = 1u64 << 63;
            Nzcv {
                n: result & sign != 0,
                z: result == 0,
                c: result < left,
                v: !(left ^ right) & (left ^ result) & sign != 0,
            }
        }
    }
}

fn compare_operation32(left: u64, right: u64, operation: CompareOperation) -> Nzcv {
    match operation {
        CompareOperation::Subtract => compare32(left, right),
        CompareOperation::Add => {
            let left = left & 0xffff_ffff;
            let right = right & 0xffff_ffff;
            let result = left.wrapping_add(right) & 0xffff_ffff;
            let sign = 1u64 << 31;
            Nzcv {
                n: result & sign != 0,
                z: result == 0,
                c: result < left,
                v: !(left ^ right) & (left ^ result) & sign != 0,
            }
        }
    }
}

fn compare32(left: u64, right: u64) -> Nzcv {
    let left = left & 0xffff_ffff;
    let right = right & 0xffff_ffff;
    let result = left.wrapping_sub(right) & 0xffff_ffff;
    let sign = 1u64 << 31;
    Nzcv {
        n: result & sign != 0,
        z: result == 0,
        c: left >= right,
        v: (left ^ right) & (left ^ result) & sign != 0,
    }
}

fn add_flags32(left: u32, right: u32) -> (u32, Nzcv) {
    let result = left.wrapping_add(right);
    let sign = 1u32 << 31;
    let flags = Nzcv {
        n: result & sign != 0,
        z: result == 0,
        c: u64::from(result) < u64::from(left),
        v: !(left ^ right) & (left ^ result) & sign != 0,
    };
    (result, flags)
}

fn add_flags(left: u64, right: u64) -> (u64, Nzcv) {
    let result = left.wrapping_add(right);
    let sign = 1u64 << 63;
    let flags = Nzcv {
        n: result & sign != 0,
        z: result == 0,
        c: result < left,
        v: !(left ^ right) & (left ^ result) & sign != 0,
    };
    (result, flags)
}

/// The value a conditional select writes: `left` when the condition holds,
/// otherwise `right` transformed by the operation.
fn select_value(op: SelectOp, left: u64, right: u64, taken: bool) -> u64 {
    if taken {
        return left;
    }
    match op {
        SelectOp::Csel => right,
        SelectOp::Csinc => right.wrapping_add(1),
        SelectOp::Csinv => !right,
        SelectOp::Csneg => right.wrapping_neg(),
    }
}

fn condition_holds(flags: Nzcv, condition: Condition) -> bool {
    match condition {
        Condition::Eq => flags.z,
        Condition::Ne => !flags.z,
        Condition::Cs => flags.c,
        Condition::Cc => !flags.c,
        Condition::Lt => flags.n != flags.v,
        Condition::Le => flags.z || flags.n != flags.v,
        Condition::Gt => !flags.z && flags.n == flags.v,
        Condition::Ge => flags.n == flags.v,
        Condition::Hi => flags.c && !flags.z,
        Condition::Ls => !flags.c || flags.z,
        Condition::Mi => flags.n,
        Condition::Pl => !flags.n,
        Condition::Vs => flags.v,
        Condition::Vc => !flags.v,
        Condition::Al => true,
    }
}

fn effective_address(
    registers: &[u64; 31],
    sp: u64,
    base_register: u8,
    offset: i64,
) -> Result<u64, TranslationError> {
    add_signed(read_sp_register(registers, sp, base_register), offset)
}

fn add_signed(base: u64, offset: i64) -> Result<u64, TranslationError> {
    if offset >= 0 {
        base.checked_add(offset as u64)
    } else {
        base.checked_sub(offset.unsigned_abs())
    }
    .ok_or(TranslationError::MemoryOutOfBounds {
        address: base,
        width: 8,
    })
}

/// One extended-register operand: widen the low bits, then shift left.
fn extend_operand(value: u64, option: crate::arm64::Extend, amount: u8) -> u64 {
    use crate::arm64::Extend;
    let widened = match option {
        Extend::Uxtb => value & 0xff,
        Extend::Uxth => value & 0xffff,
        Extend::Uxtw => value & 0xffff_ffff,
        Extend::Uxtx | Extend::Sxtx => value,
        Extend::Sxtb => (value as u8 as i8) as i64 as u64,
        Extend::Sxth => (value as u16 as i16) as i64 as u64,
        Extend::Sxtw => (value as u32 as i32) as i64 as u64,
    };
    widened << amount
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interpreter_moves_a_whole_vector_register_through_memory() {
        // `str q0, [x1]` then `ldr q1, [x1]`: sixteen bytes out and back. The Q
        // form is size 00 with opc 10 for the store and 11 for the load, which is
        // the 0x3d8 and 0x3dc top halves. This test used 0xbd00_0020 and
        // 0xbd40_0021, the word store and load, because the decoder's table said
        // size 10 with opc 00 was the 128-bit form; the assertion was right and
        // the words were the bug.
        let words: [u32; 3] = [0x3d80_0020, 0x3dc0_0021, 0xd65f_03c0];
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let function = ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        let mut memory = GuestMemory::new().expect("memory");
        memory.map_region(0x8000, vec![0; 32]).expect("scratch");
        let mut value = [0u8; 16];
        for (index, byte) in value.iter_mut().enumerate() {
            *byte = 0xa0u8.wrapping_add(index as u8);
        }
        memory.set_vector_register(0, value);
        function
            .execute_with_state([0, 0x8000, 0, 0, 0, 0], &mut memory, 100)
            .expect("the interpreter runs");
        assert_eq!(
            memory.vector_register(1),
            value,
            "the sixteen bytes came back unchanged"
        );
    }

    #[test]
    fn the_interpreter_broadcasts_and_combines_vector_registers() {
        // `dup v0.16b, w1` then `eor v2.16b, v0.16b, v1.16b`, the pair a memset
        // uses to fill a vector with one byte and to test it. The second word was
        // 0x4e21_1c22, which is size 00 with U=0 and therefore AND; EOR is the
        // same fields with U=1. The assertion never noticed because the decoder
        // called both of them EOR.
        //
        // This test seeded *vector* register 1 and read lane 0 back, which was
        // the shape of the decoder's bug rather than of the instruction: the
        // general form takes its byte from a `W` register. It now seeds `w1`,
        // and the element form is checked beside it, where the lane is the
        // source the manual names.
        let words: [u32; 3] = [0x4e01_0c20, 0x6e21_1c22, 0xd65f_03c0];
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let function = ReferenceInterpreter::compile_at(&bytes, 0x1000).expect("body");
        let mut memory = GuestMemory::new().expect("memory");
        let mut registers = [0u64; 6];
        registers[1] = 0xab;
        function
            .execute_with_state(registers, &mut memory, 100)
            .expect("the interpreter runs");
        assert_eq!(
            memory.vector_register(0),
            [0xab; 16],
            "dup filled every lane with the byte in w1"
        );
        assert_eq!(
            memory.vector_register(2),
            [0u8; 16],
            "eor of a register with itself is zero, lane by lane"
        );
    }

    #[test]
    fn a_unit_branch_names_its_target_as_a_guest_address() {
        // A body at 0x1000 whose first instruction branches backwards out of the
        // unit: the refusal names 0xe00, the address the branch names, and not
        // the body-relative offset -0x200.
        let body: Vec<u8> = 0x17ff_ff80u32.to_le_bytes().to_vec();
        let error = ReferenceInterpreter::compile_unit(&[(0x1000, body.as_slice())], 0x1000)
            .expect_err("a branch out of the unit is refused");
        match error {
            TranslationError::InvalidBranchTarget { target } => {
                assert_eq!(target, 0xe00, "the refusal names the guest address");
            }
            other => panic!("expected InvalidBranchTarget, got {other:?}"),
        }
    }

    fn plan(words: &[u32]) -> ReferenceInterpreter {
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        ReferenceInterpreter::compile(&bytes).unwrap()
    }

    #[test]
    fn an_exhausted_budget_hands_back_the_state_it_reached() {
        // The single-step answer: the budget running out is the normal way a
        // stepper asks for the next instruction, and the state it reached is
        // the thing it asked for. The error form stays for callers that treat
        // an exhausted budget as a failure.
        let code = [0xd280_0020u32, 0xd280_0061, 0xd65f_03c0]; // mov x0,#1 ; mov x1,#3 ; ret
        let bytes: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
        let function = ReferenceInterpreter::compile_at(&bytes, 0).expect("it compiles");
        let mut memory = GuestMemory::new().expect("memory");
        let state = GuestState {
            registers: [0; 31],
            sp: memory.stack_pointer(),
            flags: Nzcv::default(),
        };
        match function
            .execute_stepwise(&state, &mut memory, 1)
            .expect("one step is not an error")
        {
            ExecutionStop::BudgetExhausted(state) => {
                assert_eq!(state.registers[0], 1, "the first instruction ran");
                assert_eq!(state.registers[1], 0, "and only the first");
            }
            ExecutionStop::Returned(_) => panic!("one step of three cannot return"),
        }
        // The same run through the error-shaped API still reports the budget.
        assert!(matches!(
            function.execute_from_state(&state, &mut memory, 1),
            Err(TranslationError::StepBudgetExceeded { .. })
        ));
        // And a body that returns reports the return, not the budget.
        match function
            .execute_stepwise(&state, &mut memory, 8)
            .expect("it runs")
        {
            ExecutionStop::Returned(state) => assert_eq!(state.registers[1], 3),
            ExecutionStop::BudgetExhausted(_) => panic!("three steps of eight must return"),
        }
    }

    #[test]
    fn a_supervisor_call_surfaces_with_its_immediate() {
        // The interpreter stops where the translated block stops: same kind,
        // same immediate, and the guest's registers as they stood.
        let function = plan(&[
            0xd280_0020, // movz x0, #1
            0xd400_0801, // svc #64
            0xd65f_03c0, // ret
        ]);
        let error = function
            .execute([0; 6], &mut GuestMemory::new().unwrap(), 100)
            .expect_err("the call surfaces as an error, not a value");
        match error {
            TranslationError::GuestException { kind, immediate } => {
                assert_eq!(kind, crate::arm64::ExceptionKind::SupervisorCall);
                assert_eq!(immediate, 64, "the immediate the encoding carries");
            }
            other => panic!("expected GuestException, got {other:?}"),
        }
    }

    #[test]
    fn executes_a_branch_through_a_register_that_lands_inside_the_body() {
        // The body runs at guest address 0, so X1 holds the address of the third
        // instruction. BR X1 is a real jump: the movz before the target never
        // runs, and the value comes from the instruction it lands on.
        let function = plan(&[
            0xd280_0000, // movz x0, #0
            0xd61f_0020, // br x1
            0xd280_0020, // movz x0, #1
            0xd65f_03c0, // ret
        ]);
        assert_eq!(
            function
                .execute([0, 8, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 100)
                .unwrap(),
            1
        );
    }

    #[test]
    fn executes_a_call_through_a_register_and_sets_the_link_register() {
        // BLR X1 calls the last instruction, which returns through X30. The
        // caller copies X30 aside, clears it so its own RET ends the body, and
        // returns the copy: the answer is the address after the BLR (4), which
        // nothing but BLR could have put there.
        let function = plan(&[
            0xd63f_0020, // blr x1
            0xaa1e_03e2, // mov x2, x30
            0xcb1e_03de, // sub x30, x30, x30
            0xaa02_03e0, // mov x0, x2
            0xd65f_03c0, // ret
            0xd65f_03c0, // ret
        ]);
        assert_eq!(
            function
                .execute([0, 20, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 100)
                .unwrap(),
            4
        );
    }

    #[test]
    fn refuses_a_branch_through_a_register_that_leaves_the_body() {
        let function = plan(&[
            0xd61f_0020, // br x1
            0xd65f_03c0, // ret
        ]);
        assert_eq!(
            function.execute(
                [0, 0x4000, 0, 0, 0, 0],
                &mut GuestMemory::new().unwrap(),
                100
            ),
            Err(TranslationError::IndirectCallOutsideBody {
                mnemonic: "BR",
                register: 1,
                target: 0x4000,
            })
        );
        // A target inside the body but off an instruction boundary is refused
        // the same way rather than rounded.
        assert_eq!(
            function.execute([0, 2, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 100),
            Err(TranslationError::IndirectCallOutsideBody {
                mnemonic: "BR",
                register: 1,
                target: 2,
            })
        );
    }

    #[test]
    fn executes_iterative_fibonacci_with_conditional_and_unconditional_branches() {
        let function = plan(&[
            0xd280_0001, // movz x1, #0
            0xd280_0022, // movz x2, #1
            0xd280_0003, // movz x3, #0
            0xd280_0025, // movz x5, #1
            0xeb03_001f, // cmp x0, x3
            0x5400_00c0, // b.eq +0x18
            0x8b02_0024, // add x4, x1, x2
            0xaa02_03e1, // mov x1, x2
            0xaa04_03e2, // mov x2, x4
            0xcb05_0000, // sub x0, x0, x5
            0x17ff_fffa, // b -0x18
            0xaa01_03e0, // mov x0, x1
            0xd65f_03c0, // ret
        ]);
        for (n, expected) in [(0, 0), (1, 1), (2, 1), (5, 5), (10, 55), (20, 6765)] {
            assert_eq!(
                function
                    .execute([n, 0, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 10_000)
                    .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn executes_bounded_array_sum_with_post_index_loads() {
        let function = plan(&[
            0xd280_0003, // movz x3, #0
            0xd280_0025, // movz x5, #1
            0xb400_00a1, // cbz x1, +0x14
            0xf840_8402, // ldr x2, [x0], #8
            0x8b02_0063, // add x3, x3, x2
            0xcb05_0021, // sub x1, x1, x5
            0xb5ff_ffa1, // cbnz x1, -0x0c
            0xaa03_03e0, // mov x0, x3
            0xd65f_03c0, // ret
        ]);
        let mut memory = GuestMemory::new().unwrap();
        memory
            .map_region(
                0x1000,
                [1u64, 2, 3, 4]
                    .into_iter()
                    .flat_map(u64::to_le_bytes)
                    .collect(),
            )
            .unwrap();
        assert_eq!(
            function
                .execute([0x1000, 4, 0, 0, 0, 0], &mut memory, 100)
                .unwrap(),
            10
        );
        assert!(matches!(
            function.execute([0x2000, 1, 0, 0, 0, 0], &mut memory, 100),
            Err(TranslationError::MemoryOutOfBounds { .. })
        ));
    }

    #[test]
    fn executes_bitwise_variable_shifts_and_masks() {
        let function = plan(&[
            0xd293_c6e1, // movz x1, #0x9e37
            0xca01_0000, // eor x0, x0, x1
            0xd280_01a4, // movz x4, #13
            0x9ac4_2000, // lsl x0, x0, x4
            0xd28f_fd62, // movz x2, #0x7feb
            0xca02_0000, // eor x0, x0, x2
            0xd280_00e4, // movz x4, #7
            0x9ac4_2400, // lsr x0, x0, x4
            0xd280_1fe3, // movz x3, #0xff
            0x8a03_0000, // and x0, x0, x3
            0xd65f_03c0, // ret
        ]);
        fn reference_hash_mix(value: u64) -> u64 {
            let mut value = value ^ 0x9e37;
            value = value.wrapping_shl(13);
            value ^= 0x7feb;
            value = value.wrapping_shr(7);
            value & 0x00ff
        }
        for input in [0, 1, 42, 0xdead_beef, u64::MAX] {
            assert_eq!(
                function
                    .execute(
                        [input, 0, 0, 0, 0, 0],
                        &mut GuestMemory::new().unwrap(),
                        100
                    )
                    .unwrap(),
                reference_hash_mix(input)
            );
        }
    }

    #[test]
    fn executes_immediate_lsl_lsr_and_signed_asr() {
        let left = plan(&[0xd37f_f820, 0xd65f_03c0]); // lsl x0, x1, #1; ret
        let logical_right = plan(&[0xd341_fc20, 0xd65f_03c0]); // lsr x0, x1, #1; ret
        let arithmetic_right = plan(&[0x9341_fc20, 0xd65f_03c0]); // asr x0, x1, #1; ret
        assert_eq!(
            left.execute([0, 3, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 10),
            Ok(6)
        );
        assert_eq!(
            logical_right.execute(
                [0, 0x8000_0000_0000_0000, 0, 0, 0, 0],
                &mut GuestMemory::new().unwrap(),
                10
            ),
            Ok(0x4000_0000_0000_0000)
        );
        assert_eq!(
            arithmetic_right.execute(
                [0, (-8i64) as u64, 0, 0, 0, 0],
                &mut GuestMemory::new().unwrap(),
                10
            ),
            Ok((-4i64) as u64)
        );
    }

    #[test]
    fn executes_flag_setting_immediate_sub_and_add() {
        // subs x0, x0, #1; ret
        let sub = plan(&[0xf1000400, 0xd65f03c0]);
        assert_eq!(
            sub.execute([5, 0, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 10),
            Ok(4)
        );
        // adds x0, x1, #4096; ret
        let add = plan(&[0xb1400420, 0xd65f03c0]);
        assert_eq!(
            add.execute([0, 1, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 10),
            Ok(4097)
        );
    }

    #[test]
    fn executes_multiply_add_subtract_high_and_extract() {
        // mul x0, x1, x2: the MADD alias with a zero addend.
        let mul = plan(&[0x9b027c20, 0xd65f03c0]);
        assert_eq!(
            mul.execute([0, 3, 5, 0, 0, 0], &mut GuestMemory::new().unwrap(), 10),
            Ok(15)
        );
        // madd x0, x1, x2, x3: the addend has to be part of the result.
        let madd = plan(&[0x9b020c20, 0xd65f03c0]);
        assert_eq!(
            madd.execute([0, 3, 5, 7, 0, 0], &mut GuestMemory::new().unwrap(), 10),
            Ok(22)
        );
        // msub x0, x1, x2, x3
        let msub = plan(&[0x9b028c20, 0xd65f03c0]);
        assert_eq!(
            msub.execute([0, 3, 5, 100, 0, 0], &mut GuestMemory::new().unwrap(), 10),
            Ok(85)
        );
        // umulh x0, x1, x2: 2^63 * 4 needs the high half, which is 2.
        let umulh = plan(&[0x9bc27c20, 0xd65f03c0]);
        assert_eq!(
            umulh.execute(
                [0, 1 << 63, 4, 0, 0, 0],
                &mut GuestMemory::new().unwrap(),
                10
            ),
            Ok(2)
        );
        // `extr x0, x1, x2, #4` with Xn = x1 = 0xf0 and Xm = x2 = 0xab. Xn is
        // the high half and Xm the low half, so the result is
        // (0xab >> 4) | (0xf0 << 60). 0xf0 << 60 is zero - the low four bits of
        // 0xf0 are what would land in a 64-bit register and they are all zero -
        // so the answer is 0xa. The expectation here used to be the other
        // reading, and the interpreter had the registers exchanged the same
        // way, so the two agreed with each other and with nothing else.
        let extr = plan(&[0x93c21020, 0xd65f03c0]);
        assert_eq!(
            extr.execute(
                [0, 0xf0, 0xab, 0, 0, 0],
                &mut GuestMemory::new().unwrap(),
                10
            ),
            Ok(0xa)
        );
    }

    #[test]
    fn executes_and_orr_and_eor_register_operations() {
        let operations = [
            (0x8a02_0020, 0x08), // and x0, x1, x2
            (0xaa02_0020, 0x0e), // orr x0, x1, x2
            (0xca02_0020, 0x06), // eor x0, x1, x2
        ];
        for (word, expected) in operations {
            let function = plan(&[word, 0xd65f_03c0]);
            assert_eq!(
                function
                    .execute(
                        [0, 0x0a, 0x0c, 0, 0, 0],
                        &mut GuestMemory::new().unwrap(),
                        10
                    )
                    .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn cmp_and_conditional_branches_cover_signed_and_equality_conditions() {
        let cases = [
            (0, 5, 5, true),
            (1, 5, 5, false),
            (11, (-2i64) as u64, 1, true),
            (13, (-2i64) as u64, 1, true),
            (12, 3, 1, true),
            (10, 3, 1, true),
            (11, 3, 1, false),
            (12, (-2i64) as u64, 1, false),
        ];
        for (condition, left, right, expected) in cases {
            let branch = 0x5400_0060 | condition;
            let function = plan(&[
                0xeb01_001f, // cmp x0, x1
                branch,      // b.<cond> +12
                0xd280_0000, // movz x0, #0
                0xd65f_03c0, // ret
                0xd280_0020, // movz x0, #1
                0xd65f_03c0, // ret
            ]);
            assert_eq!(
                function
                    .execute(
                        [left, right, 0, 0, 0, 0],
                        &mut GuestMemory::new().unwrap(),
                        20
                    )
                    .unwrap(),
                u64::from(expected),
                "condition code {condition:#x}, {left:#x} vs {right:#x}"
            );
        }
    }

    #[test]
    fn cmp_immediate_updates_flags_for_conditional_branches() {
        let function = plan(&[
            0xf100_041f, // cmp x0, #1
            0x5400_0060, // b.eq +12
            0xd280_0000, // movz x0, #0
            0xd65f_03c0, // ret
            0xd280_0020, // movz x0, #1
            0xd65f_03c0, // ret
        ]);
        assert_eq!(
            function
                .execute([1, 0, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 20)
                .unwrap(),
            1
        );
        assert_eq!(
            function
                .execute([2, 0, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 20)
                .unwrap(),
            0
        );
    }

    #[test]
    fn stack_pairs_preserve_link_register_around_bl() {
        let function = plan(&[
            0xa9bf_7bfd, // stp x29, x30, [sp, #-16]!
            0x9400_0003, // bl +12
            0xa8c1_7bfd, // ldp x29, x30, [sp], #16
            0xd65f_03c0, // ret
            0xd280_0540, // movz x0, #42
            0xd65f_03c0, // ret
        ]);
        assert_eq!(
            function
                .execute([0; 6], &mut GuestMemory::new().unwrap(), 100)
                .unwrap(),
            42
        );
    }

    #[test]
    fn tbz_and_tbnz_test_low_and_high_bits() {
        let function = plan(&[
            0xd280_0001, // movz x1, #0
            0x3618_0040, // tbz x0, #3, +8
            0xd280_0021, // movz x1, #1
            0xb7f8_0040, // tbnz x0, #63, +8
            0x9100_0821, // add x1, x1, #2
            0xaa01_03e0, // mov x0, x1
            0xd65f_03c0, // ret
        ]);
        for (value, expected) in [(0u64, 2u64), (8, 3), (1 << 63, 0), ((1 << 63) | 8, 1)] {
            assert_eq!(
                function
                    .execute([value, 0, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 20)
                    .unwrap(),
                expected,
                "value={value:#x}"
            );
        }
    }

    #[test]
    fn immediate_load_store_and_memory_bounds_are_checked() {
        let function = plan(&[
            0xf940_0402, // ldr x2, [x0, #8]
            0xf900_0802, // str x2, [x0, #16]
            0xaa02_03e0, // mov x0, x2
            0xd65f_03c0, // ret
        ]);
        let mut memory = GuestMemory::new().unwrap();
        memory.map_zeroed(0x1000, 24).unwrap();
        memory.write_u64(0x1008, 42).unwrap();
        assert_eq!(
            function
                .execute([0x1000, 0, 0, 0, 0, 0], &mut memory, 100)
                .unwrap(),
            42
        );
        assert_eq!(memory.read_u64(0x1010), Ok(42));
    }

    #[test]
    fn enforces_branch_targets_and_step_budget() {
        let loop_forever = plan(&[0x1400_0000, 0xd65f_03c0]);
        assert_eq!(
            loop_forever.execute([0; 6], &mut GuestMemory::new().unwrap(), 10),
            Err(TranslationError::StepBudgetExceeded { max_steps: 10 })
        );
        assert!(matches!(
            ReferenceInterpreter::compile(
                &[0x17ff_fffe, 0xd65f_03c0]
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>()
            ),
            Err(TranslationError::InvalidBranchTarget { .. })
        ));
    }

    #[test]
    fn subtracts_when_destination_aliases_the_right_operand() {
        // sub x0, x1, x0; ret: rd == rm, result is X1 - X0.
        let function = plan(&[0xcb00_0020, 0xd65f_03c0]);
        assert_eq!(
            function.execute([8, 50, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 10),
            Ok(42)
        );
    }

    #[test]
    fn subtracts_when_destination_aliases_the_left_operand() {
        // sub x0, x0, x1; ret: rd == rn, result is X0 - X1.
        let function = plan(&[0xcb01_0000, 0xd65f_03c0]);
        assert_eq!(
            function.execute([50, 8, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 10),
            Ok(42)
        );
    }

    #[test]
    fn subtracts_when_all_operands_alias() {
        // sub x0, x0, x0; ret: rd == rn == rm.
        let function = plan(&[0xcb00_0000, 0xd65f_03c0]);
        assert_eq!(
            function.execute([42, 8, 0, 0, 0, 0], &mut GuestMemory::new().unwrap(), 10),
            Ok(0)
        );
    }
}
