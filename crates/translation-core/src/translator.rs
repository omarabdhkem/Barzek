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

/// Frame slots used to pass memory access arguments to host helpers.
const HELPER_MEMORY_SLOT: usize = CONTEXT_SLOT + 8;
const HELPER_ADDRESS_SLOT: usize = HELPER_MEMORY_SLOT + 8;
const HELPER_VALUE_SLOT: usize = HELPER_ADDRESS_SLOT + 8;

/// Bytes the translated function reserves on the host stack.
///
/// The frame holds the register file, stack pointer, flags, context pointer
/// and host-helper arguments. Its size keeps `rsp` 16-byte aligned inside the
/// block: the caller's `call` leaves it eight bytes off, and the frame moves
/// it back before anything in the block can call into the host.
const FRAME_SIZE: usize = 296;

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
            | Arm64Instruction::And { .. }
            | Arm64Instruction::Orr { .. }
            | Arm64Instruction::Eor { .. }
            | Arm64Instruction::Lsl { .. }
            | Arm64Instruction::Lsr { .. }
            | Arm64Instruction::Asr { .. }
            | Arm64Instruction::MovRegister { .. }
            | Arm64Instruction::MovImmediate { .. }
            | Arm64Instruction::MovKeep { .. }
            | Arm64Instruction::Load { .. }
            | Arm64Instruction::Store { .. }
            | Arm64Instruction::Return
    )
}

const RAX: u8 = 0;
const RSP: u8 = 4;
const R11: u8 = 11;

unsafe extern "C" {
    fn translation_core_read_memory_bridge();
    fn translation_core_write_memory_bridge();
}

core::arch::global_asm!(
    r#"
    .text
    .global translation_core_read_memory_bridge
    .type translation_core_read_memory_bridge,@function
translation_core_read_memory_bridge:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    call {read_helper}
    add rsp, 8
    ret
    .size translation_core_read_memory_bridge, .-translation_core_read_memory_bridge

    .global translation_core_write_memory_bridge
    .type translation_core_write_memory_bridge,@function
translation_core_write_memory_bridge:
    push rax
    mov rdi, [rsp]
    mov rsi, [rsp + {memory_slot}]
    mov rdx, [rsp + {address_slot}]
    mov rcx, [rsp + {value_slot}]
    call {write_helper}
    add rsp, 8
    ret
    .size translation_core_write_memory_bridge, .-translation_core_write_memory_bridge
    "#,
    memory_slot = const HELPER_MEMORY_SLOT + 16,
    address_slot = const HELPER_ADDRESS_SLOT + 16,
    value_slot = const HELPER_VALUE_SLOT + 16,
    read_helper = sym read_memory_helper,
    write_helper = sym write_memory_helper,
);

extern "C" fn read_memory_helper(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
) -> u64 {
    // SAFETY: the translated block receives these pointers from its live context.
    match unsafe { &*memory }.read_u64(address) {
        Ok(value) => value,
        Err(_) => {
            // SAFETY: the same context pointer was supplied to the translated block.
            unsafe { (*context).fault = 1 };
            0
        }
    }
}

extern "C" fn write_memory_helper(
    context: *mut GuestContext,
    memory: *mut GuestMemory,
    address: u64,
    value: u64,
) {
    // SAFETY: the translated block receives these pointers from its live context.
    if unsafe { &mut *memory }.write_u64(address, value).is_err() {
        // SAFETY: the same context pointer was supplied to the translated block.
        unsafe { (*context).fault = 1 };
    }
}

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
            Arm64Instruction::And {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => self.lower_logical(0x23, rd, rn, rm, shift, amount),
            Arm64Instruction::Orr {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => self.lower_logical(0x0b, rd, rn, rm, shift, amount),
            Arm64Instruction::Eor {
                rd,
                rn,
                rm,
                shift,
                amount,
            } => self.lower_logical(0x33, rd, rn, rm, shift, amount),
            Arm64Instruction::Lsl { rd, rn, amount } => {
                self.load_frame(RAX, register_offset(rn as usize));
                self.shift_immediate(RAX, arm64::Shift::Lsl, amount);
                self.store_frame(register_offset(rd as usize), RAX);
            }
            Arm64Instruction::Lsr { rd, rn, amount } => {
                self.load_frame(RAX, register_offset(rn as usize));
                self.shift_immediate(RAX, arm64::Shift::Lsr, amount);
                self.store_frame(register_offset(rd as usize), RAX);
            }
            Arm64Instruction::Asr { rd, rn, amount } => {
                self.load_frame(RAX, register_offset(rn as usize));
                self.shift_immediate(RAX, arm64::Shift::Asr, amount);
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
            Arm64Instruction::MovKeep {
                rd,
                immediate,
                shift,
            } => {
                self.load_frame(RAX, register_offset(rd as usize));
                self.mov_imm64(R11, !(0xffffu64 << shift));
                self.alu_register(0x23, RAX, R11);
                self.mov_imm64(R11, immediate << shift);
                self.alu_register(0x0b, RAX, R11);
                self.store_frame(register_offset(rd as usize), RAX);
            }
            Arm64Instruction::Load { rt, rn, offset } => {
                self.lower_memory(true, rt, rn, offset);
            }
            Arm64Instruction::Store { rt, rn, offset } => {
                self.lower_memory(false, rt, rn, offset);
            }
            Arm64Instruction::Return => {}
            _ => {}
        }
    }

    fn lower_memory(&mut self, load: bool, rt: u8, rn: u8, offset: i64) {
        let base_offset = if rn == 31 {
            SP_OFFSET
        } else {
            register_offset(rn as usize)
        };
        self.load_frame(R11, base_offset);
        if offset != 0 {
            self.add_immediate(R11, offset as i32);
        }
        self.store_frame(HELPER_ADDRESS_SLOT, R11);

        if !load {
            if rt == 31 {
                self.code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
            } else {
                self.load_frame(RAX, register_offset(rt as usize));
            }
            self.store_frame(HELPER_VALUE_SLOT, RAX);
        }

        self.load_frame(RAX, CONTEXT_SLOT);
        self.mem_op(
            0x8b,
            R11,
            RAX,
            std::mem::offset_of!(GuestContext, memory) as i32,
        );
        self.store_frame(HELPER_MEMORY_SLOT, R11);
        let helper = if load {
            translation_core_read_memory_bridge as *const () as usize
        } else {
            translation_core_write_memory_bridge as *const () as usize
        };
        self.mov_imm64(R11, helper as u64);
        self.code.extend_from_slice(&[0x41, 0xff, 0xd3]); // call r11

        if load && rt != 31 {
            self.store_frame(register_offset(rt as usize), RAX);
        }
    }

    fn lower_logical(
        &mut self,
        opcode: u8,
        rd: u8,
        rn: u8,
        rm: u8,
        shift: arm64::Shift,
        amount: u8,
    ) {
        if rn == 31 {
            self.code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
        } else {
            self.load_frame(RAX, register_offset(rn as usize));
        }
        self.load_frame(R11, register_offset(rm as usize));
        self.shift_immediate(R11, shift, amount);
        self.alu_register(opcode, RAX, R11);
        self.store_frame(register_offset(rd as usize), RAX);
    }

    fn alu_register(&mut self, opcode: u8, reg: u8, rm: u8) {
        self.rex(reg, 0, rm);
        self.code.push(opcode);
        self.code.push(0xc0 | ((reg & 7) << 3) | (rm & 7));
    }

    fn shift_immediate(&mut self, reg: u8, shift: arm64::Shift, amount: u8) {
        if amount == 0 {
            return;
        }
        let group = match shift {
            arm64::Shift::Lsl => 4,
            arm64::Shift::Lsr => 5,
            arm64::Shift::Asr => 7,
        };
        self.rex(0, 0, reg);
        self.code.push(0xc1);
        self.code.push(0xc0 | (group << 3) | (reg & 7));
        self.code.push(amount);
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

    fn add_immediate(&mut self, reg: u8, immediate: i32) {
        self.rex(0, 0, reg);
        self.code.push(0x81);
        self.code.push(0xc0 | (reg & 7));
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
    fn lowers_movz_at_all_halfword_positions() {
        let immediate = 0x1234u64;
        for hw in 0..4 {
            let shift = hw * 16;
            let movz = 0xd280_0000 | (hw << 21) | ((immediate as u32) << 5);
            let (result, context) = run(&[movz, 0xd65f_03c0], [u64::MAX; 6]);
            assert_eq!(result, immediate << shift);
            assert_eq!(context.registers[0], immediate << shift);
        }
    }

    #[test]
    fn lowers_movk_at_all_halfword_positions() {
        let initial = 0x1122_3344_5566_7788u64;
        let immediate = 0xabcd_u64;
        for hw in 0..4 {
            let shift = hw * 16;
            let movk = 0xf280_0000 | (hw << 21) | ((immediate as u32) << 5);
            let (result, context) = run(&[movk, 0xd65f_03c0], [initial, 0, 0, 0, 0, 0]);
            let expected = (initial & !(0xffff << shift)) | (immediate << shift);
            assert_eq!(result, expected);
            assert_eq!(context.registers[0], expected);
        }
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
    fn lowers_logical_register_instructions_with_shifts() {
        let (and_result, _) = run(&[0x8a42_0820, 0xd65f_03c0], [0, 0xff00, 0x1234, 0, 0, 0]);
        assert_eq!(and_result, 0x400);

        let (orr_result, _) = run(
            &[0xaa82_0420, 0xd65f_03c0],
            [0, 0x123, 0x8000_0000_0000_0000, 0, 0, 0],
        );
        assert_eq!(orr_result, 0xc000_0000_0000_0123);

        let (eor_result, _) = run(&[0xca02_0c20, 0xd65f_03c0], [0, 0x55, 0x13, 0, 0, 0]);
        assert_eq!(eor_result, 0x55 ^ (0x13 << 3));
    }

    #[test]
    fn lowers_immediate_shift_instructions() {
        let (_, context) = run(
            &[
                0xd37b_e862, // LSL X2, X3, #5
                0xd344_fca4, // LSR X4, X5, #4
                0x9343_fc06, // ASR X6, X0, #3
                0xd65f_03c0,
            ],
            [0xffff_ffff_ffff_fff8, 0, 0, 0x123, 0, 0x8000_0000_0000_0000],
        );
        assert_eq!(context.registers[2], 0x123 << 5);
        assert_eq!(context.registers[4], 0x0800_0000_0000_0000);
        assert_eq!(context.registers[6], u64::MAX);
    }

    #[test]
    fn copies_between_guest_registers() {
        let (result, context) = run(&[0xaa01_03e0, 0xd65f_03c0], [7, 7, 0, 0, 0, 0]);
        assert_eq!(result, 7);
        assert_eq!(context.registers[0], 7);
    }

    #[test]
    fn stores_then_loads_a_value_through_guest_memory() {
        let function: [u32; 3] = [0xf900_0401, 0xf940_0402, 0xd65f_03c0]; // str x1, [x0, #8]; ldr x2, [x0, #8]; ret
        let bytes: Vec<u8> = function
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let block = translate(&bytes).expect("translate");
        let executable = ExecutableCode::from_code(&block).expect("seal translated block");
        let mut memory = GuestMemory::new().expect("guest memory");
        memory.map_zeroed(0x1000, 16).expect("map guest memory");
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

        let value = 0x0123_4567_89ab_cdef;
        let result = entry(0x1000, value, 0, 0, 0, 0, &mut context);

        assert_eq!(result, 0x1000);
        assert_eq!(context.registers[2], value);
        assert_eq!(memory.read_u64(0x1008), Ok(value));
        assert_eq!(context.fault, 0);
    }

    #[test]
    fn preserves_guest_registers_across_memory_helper_calls() {
        let function: [u32; 3] = [0xf900_0401, 0xf940_0402, 0xd65f_03c0]; // str x1, [x0, #8]; ldr x2, [x0, #8]; ret
        let bytes: Vec<u8> = function
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let block = translate(&bytes).expect("translate");
        let executable = ExecutableCode::from_code(&block).expect("seal translated block");
        let mut memory = GuestMemory::new().expect("guest memory");
        memory.map_zeroed(0x1000, 16).expect("map guest memory");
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

        let value = 0x0123_4567_89ab_cdef;
        let arguments = [0x1000, value, 0x2222, 0x3333, 0x4444, 0x5555];
        let result = entry(
            arguments[0],
            arguments[1],
            arguments[2],
            arguments[3],
            arguments[4],
            arguments[5],
            &mut context,
        );

        assert_eq!(result, arguments[0]);
        assert_eq!(context.registers[0], arguments[0]);
        assert_eq!(context.registers[1], arguments[1]);
        assert_eq!(context.registers[2], value);
        assert_eq!(context.registers[3], arguments[3]);
        assert_eq!(context.registers[4], arguments[4]);
        assert_eq!(context.registers[5], arguments[5]);
        assert_eq!(memory.read_u64(0x1008), Ok(value));
        assert_eq!(context.fault, 0);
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

    #[test]
    fn subtracts_when_destination_aliases_the_right_operand() {
        // sub x0, x1, x0; ret: rd == rm, result is X1 - X0.
        let (result, context) = run(&[0xcb00_0020, 0xd65f_03c0], [8, 50, 0, 0, 0, 0]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[0], 42);
        assert_eq!(context.registers[1], 50);
    }

    #[test]
    fn subtracts_when_destination_aliases_the_left_operand() {
        // sub x0, x0, x1; ret: rd == rn, result is X0 - X1.
        let (result, context) = run(&[0xcb01_0000, 0xd65f_03c0], [50, 8, 0, 0, 0, 0]);
        assert_eq!(result, 42);
        assert_eq!(context.registers[0], 42);
        assert_eq!(context.registers[1], 8);
    }

    #[test]
    fn subtracts_when_all_operands_alias() {
        // sub x0, x0, x0; ret: rd == rn == rm.
        let (result, context) = run(&[0xcb00_0000, 0xd65f_03c0], [42, 8, 0, 0, 0, 0]);
        assert_eq!(result, 0);
        assert_eq!(context.registers[0], 0);
        assert_eq!(context.registers[1], 8);
    }
}
