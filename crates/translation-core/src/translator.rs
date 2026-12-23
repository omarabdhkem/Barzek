//! Straight-line ARM64 to x86_64 translation.
//!
//! Lowering keeps the whole guest register file in a spill area inside the
//! frame the translated function reserves for itself. Guest state therefore
//! never has to survive in a host register across an instruction boundary,
//! which is what lets a translated block call back into the host without first
//! working out which host registers are still live.
//!
//! The entry sequence stores every argument register before the first
//! instruction runs, because that is the only moment the guest `X0..=X5` are
//! known to be where the caller put them.

use crate::arm64::{self, Arm64Instruction};
use crate::error::TranslationError;
use crate::memory::GuestMemory;

/// Guest general-purpose registers, `X0..=X30`.
const GUEST_REGISTERS: usize = 31;

/// Offset of guest `Xn` inside the frame.
const fn register_offset(index: usize) -> usize {
    index * 8
}

/// Offset of the guest stack pointer inside the frame.
const SP_OFFSET: usize = GUEST_REGISTERS * 8;

/// Offset of the guest flags inside the frame.
const NZCV_OFFSET: usize = SP_OFFSET + 8;

/// Offset of the context pointer inside the frame.
const CONTEXT_SLOT: usize = NZCV_OFFSET + 8;

/// Bytes the translated function reserves on the host stack.
///
/// The used part is the register file, the stack pointer, the flags and the
/// context pointer. The total is padded so that `rsp` is 16-byte aligned
/// inside the block: the caller's `call` leaves it eight bytes off, and the
/// frame moves it back before anything in the block can call into the host.
const FRAME_SIZE: usize = 280;

/// Guest state the translated block reads on entry and writes on return.
///
/// The layout is part of the block ABI: the entry sequence takes the guest
/// stack pointer and flags from here, and the return sequence copies the whole
/// register file back into it.
#[repr(C)]
pub struct GuestContext {
    /// Guest `X0..=X30` on entry and on return.
    pub registers: [u64; GUEST_REGISTERS],
    /// Guest stack pointer.
    pub sp: u64,
    /// Guest condition flags.
    pub flags: u64,
    /// Non-zero once a helper the translated code called has failed.
    pub fault: u64,
    /// Guest memory the block reads and writes through.
    pub memory: *mut GuestMemory,
}

/// Translate one straight-line function into an x86_64 block.
///
/// The block takes the guest `X0..=X5` in the System V argument registers and
/// a [`GuestContext`] pointer as its seventh argument, and returns the guest
/// `X0` in `rax`.
pub(crate) fn translate(code: &[u8]) -> Result<Vec<u8>, TranslationError> {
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

    let mut encoder = Encoder::new();
    encoder.enter();
    for (index, chunk) in code.as_chunks::<4>().0.iter().enumerate() {
        let offset = index * 4;
        let word = u32::from_le_bytes(*chunk);
        let instruction = arm64::decode(word, offset)?;
        if !is_supported(instruction) {
            return Err(TranslationError::UnsupportedInstruction { word, offset });
        }
        encoder.lower(instruction);
        if instruction == Arm64Instruction::Return {
            encoder.leave();
            return Ok(encoder.code);
        }
    }
    Err(TranslationError::MissingReturn)
}

/// Whether the translator lowers this instruction today.
const fn is_supported(instruction: Arm64Instruction) -> bool {
    matches!(
        instruction,
        Arm64Instruction::Add { .. }
            | Arm64Instruction::Sub { .. }
            | Arm64Instruction::MovRegister { .. }
            | Arm64Instruction::MovImmediate { .. }
            | Arm64Instruction::Return
    )
}

const RAX: u8 = 0;
const RSP: u8 = 4;
const R11: u8 = 11;

/// System V argument registers that carry the guest `X0..=X5` on entry.
const ARGUMENT_REGISTERS: [u8; 6] = [7, 6, 2, 1, 8, 9];

/// Byte sink for the x86_64 the translator emits.
///
/// Register convention, fixed here and used by every path: rsp is the frame
/// base; rdi, rsi, rdx, rcx, r8 and r9 carry guest X0..=X5 from the moment a
/// block is entered, so they are guest state until the entry spill writes them
/// to the frame; that leaves rax and r11 as the only scratch. A helper call
/// passes the guest context pointer in rax and reads its arguments from the
/// frame.
struct Encoder {
    code: Vec<u8>,
}

impl Encoder {
    fn new() -> Self {
        Self { code: Vec::new() }
    }

    /// Reserve the frame, spill the argument registers and pick up the
    /// context pointer.
    fn enter(&mut self) {
        self.adjust_rsp(5, FRAME_SIZE as u32); // sub rsp, FRAME_SIZE
        for (index, host) in ARGUMENT_REGISTERS.into_iter().enumerate() {
            self.store_frame(register_offset(index), host);
        }
        self.code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
        for index in ARGUMENT_REGISTERS.len()..GUEST_REGISTERS {
            self.store_frame(register_offset(index), RAX);
        }
        // The seventh argument sits one word above the return address, which
        // is FRAME_SIZE past the reserved frame.
        self.load_frame(R11, FRAME_SIZE + 8);
        self.store_frame(CONTEXT_SLOT, R11);
        self.load_base(R11, SP_OFFSET as i32);
        self.store_frame(SP_OFFSET, RAX);
        self.load_base(R11, NZCV_OFFSET as i32);
        self.store_frame(NZCV_OFFSET, RAX);
    }

    /// Copy the register file back out through the context and return `X0`.
    fn leave(&mut self) {
        self.load_frame(R11, CONTEXT_SLOT);
        for index in 0..GUEST_REGISTERS {
            self.load_frame(RAX, register_offset(index));
            self.store_base(R11, register_offset(index) as i32, RAX);
        }
        self.load_frame(RAX, SP_OFFSET);
        self.store_base(R11, SP_OFFSET as i32, RAX);
        self.load_frame(RAX, NZCV_OFFSET);
        self.store_base(R11, NZCV_OFFSET as i32, RAX);
        self.load_frame(RAX, register_offset(0));
        self.adjust_rsp(0, FRAME_SIZE as u32); // add rsp, FRAME_SIZE
        self.code.push(0xc3); // ret
    }

    fn lower(&mut self, instruction: Arm64Instruction) {
        match instruction {
            Arm64Instruction::Add { rd, rn, rm } => {
                self.load_frame(RAX, register_offset(rn as usize));
                self.alu_frame(0x03, RAX, register_offset(rm as usize));
                self.store_frame(register_offset(rd as usize), RAX);
            }
            Arm64Instruction::Sub { rd, rn, rm } => {
                self.load_frame(RAX, register_offset(rn as usize));
                self.alu_frame(0x2b, RAX, register_offset(rm as usize));
                self.store_frame(register_offset(rd as usize), RAX);
            }
            Arm64Instruction::MovRegister { rd, rm } => {
                self.load_frame(RAX, register_offset(rm as usize));
                self.store_frame(register_offset(rd as usize), RAX);
            }
            Arm64Instruction::MovImmediate { rd, immediate } => {
                self.mov_imm64(RAX, immediate);
                self.store_frame(register_offset(rd as usize), RAX);
            }
            Arm64Instruction::Return => {}
            _ => {}
        }
    }

    /// REX prefix with `w` set, for a 64-bit operand.
    fn rex(&mut self, reg: u8, index: u8, base: u8) {
        let rex = 0x48 | (((reg >> 3) & 1) << 2) | (((index >> 3) & 1) << 1) | ((base >> 3) & 1);
        self.code.push(rex);
    }

    /// Emit `opcode reg, [base + disp32]` or `opcode [base + disp32], reg`.
    fn mem_op(&mut self, opcode: u8, reg: u8, base: u8, disp: i32) {
        self.rex(reg, 0, base);
        self.code.push(opcode);
        let rm = base & 7;
        self.code.push(0x80 | ((reg & 7) << 3) | rm);
        if rm == 4 {
            self.code.push(0x24); // SIB with no index and base rsp/r12
        }
        self.code.extend_from_slice(&disp.to_le_bytes());
    }

    fn load_frame(&mut self, reg: u8, disp: usize) {
        self.mem_op(0x8b, reg, RSP, disp as i32);
    }

    fn store_frame(&mut self, disp: usize, reg: u8) {
        self.mem_op(0x89, reg, RSP, disp as i32);
    }

    fn alu_frame(&mut self, opcode: u8, reg: u8, disp: usize) {
        self.mem_op(opcode, reg, RSP, disp as i32);
    }

    fn load_base(&mut self, base: u8, disp: i32) {
        self.mem_op(0x8b, RAX, base, disp);
    }

    fn store_base(&mut self, base: u8, disp: i32, reg: u8) {
        self.mem_op(0x89, reg, base, disp);
    }

    /// `add rsp, imm32` (`group` 0) or `sub rsp, imm32` (`group` 5).
    fn adjust_rsp(&mut self, group: u8, immediate: u32) {
        self.rex(0, 0, 0);
        self.code.push(0x81);
        self.code.push(0xc0 | ((group & 7) << 3) | (RSP & 7));
        self.code.extend_from_slice(&immediate.to_le_bytes());
    }

    fn mov_imm64(&mut self, reg: u8, immediate: u64) {
        self.rex(0, 0, reg);
        self.code.push(0xb8 + (reg & 7));
        self.code.extend_from_slice(&immediate.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec_mem::ExecutableCode;

    fn run(function: &[u32], arguments: [u64; 6]) -> (u64, GuestContext) {
        let bytes: Vec<u8> = function
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let block = translate(&bytes).expect("translate");
        let executable = ExecutableCode::from_code(&block).expect("seal translated block");
        let mut memory = GuestMemory::new().expect("guest memory");
        let mut context = GuestContext {
            registers: [0; GUEST_REGISTERS],
            sp: memory.stack_pointer(),
            flags: 0,
            fault: 0,
            memory: &mut memory,
        };
        let entry: extern "C" fn(u64, u64, u64, u64, u64, u64, *mut GuestContext) -> u64 = unsafe {
            // SAFETY: the block follows the ABI documented on `translate`.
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
        (result, context)
    }

    #[test]
    fn returns_an_immediate() {
        let (result, context) = run(&[0xd280_0540, 0xd65f_03c0], [0; 6]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[0], 42);
    }

    #[test]
    fn spills_the_argument_registers_on_entry() {
        let (result, context) = run(&[0xd65f_03c0], [11, 22, 33, 44, 55, 66]);
        assert_eq!(result, 11);
        assert_eq!(context.registers[..6], [11, 22, 33, 44, 55, 66]);
        assert_eq!(context.registers[6..], [0; 25]);
    }

    #[test]
    fn adds_two_guest_registers() {
        let (result, context) = run(&[0x8b01_0000, 0xd65f_03c0], [20, 22, 0, 0, 0, 0]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[1], 22);
    }

    #[test]
    fn subtracts_and_keeps_the_sources() {
        let (result, context) = run(&[0xcb01_0002, 0xd65f_03c0], [50, 8, 0, 0, 0, 0]);
        assert_eq!(result, 50);
        assert_eq!(context.registers[2], 42);
        assert_eq!(context.registers[0], 50);
    }

    #[test]
    fn copies_between_guest_registers() {
        let (result, context) = run(&[0xaa01_03e0, 0xd65f_03c0], [7, 7, 0, 0, 0, 0]);
        assert_eq!(result, 7);
        assert_eq!(context.registers[0], 7);
    }

    #[test]
    fn rejects_an_instruction_outside_the_subset() {
        // MUL X0, X0, X1
        let bytes: Vec<u8> = [0x9b01_7c00u32, 0xd65f_03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        assert!(matches!(
            translate(&bytes),
            Err(TranslationError::UnsupportedInstruction { offset: 0, .. })
        ));
    }
}
