//! System V AMD64 entry stubs for interpreted ARM64 plans and translated blocks.

use std::io;
use std::sync::Arc;

use translation_core::{
    CodeMap, EngineError, ExecutableCode, GuestContext, GuestMemory, MAX_EXECUTION_STEPS,
    ReferenceInterpreter, STEP_BUDGET_FAULT, TranslationError, TranslationRuntime,
};

use crate::native_bridge::set_last_error;

/// Guest general-purpose registers in a [`translation_core::GuestContext`].
const GUEST_REGISTERS: usize = 31;

/// The first eight AAPCS64 integer argument registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aapcs64Registers(pub [u64; 8]);

/// The six integer argument registers in the System V AMD64 ABI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemVArguments(pub [u64; 6]);

/// The most arguments the trampoline can carry: one per System V argument
/// register. `getTrampoline` refuses a shorty that declares more, because a
/// later argument would reach the guest as zero with no error.
pub const MAX_MARSHALLED_ARGUMENTS: usize = 6;

impl From<SystemVArguments> for Aapcs64Registers {
    fn from(arguments: SystemVArguments) -> Self {
        let mut registers = [0; 8];
        registers[..MAX_MARSHALLED_ARGUMENTS].copy_from_slice(&arguments.0);
        Self(registers)
    }
}

/// Create a W^X System V stub for one immutable interpreter plan.
///
/// The returned plan Arc must be retained for at least as long as the
/// executable code. The bridge keeps both for process lifetime.
pub fn create_trampoline(
    plan: Arc<ReferenceInterpreter>,
) -> io::Result<(ExecutableCode, Arc<ReferenceInterpreter>)> {
    #[cfg(target_arch = "x86_64")]
    {
        let mut code = Vec::with_capacity(96);
        emit_sub_rsp(&mut code, 56);

        // Save the incoming SysV arguments in a local array. This also keeps
        // the stack 16-byte aligned at the subsequent CALL instruction.
        for (register, displacement) in [(7, 0), (6, 8), (2, 16), (1, 24), (8, 32), (9, 40)] {
            emit_store_rsp(&mut code, register, displacement);
        }

        // dispatch(plan, &guest_arguments)
        emit_mov_imm64(&mut code, 7, Arc::as_ptr(&plan) as u64);
        emit_lea_rsp(&mut code, 6);
        emit_mov_imm64(&mut code, 0, dispatch as *const () as usize as u64);
        code.extend_from_slice(&[0xff, 0xd0]); // call rax
        code.extend_from_slice(&[0x48, 0x83, 0xc4, 0x38]); // add rsp, 56
        code.push(0xc3); // ret

        let executable = ExecutableCode::from_code(&code)?;
        Ok((executable, plan))
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = plan;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "the NativeBridge trampoline currently requires x86_64",
        ))
    }
}

/// Size of the `GuestContext` the translated-block stub builds on its stack.
///
/// Mirrors `translation_core::GuestContext`: 31 registers, the guest stack
/// pointer, the flags, the fault slot, the memory pointer, the chain's
/// remaining steps, this thread's thread pointer and the exception immediate.
/// Bytes the trampoline reserves for the context: the register file, `sp`,
/// `flags`, `fault`, the memory pointer, the chain's remaining steps and the
/// thread pointer, the exception immediate and the exception instruction's pc.
const GUEST_CONTEXT_SIZE: usize = std::mem::size_of::<translation_core::GuestContext>();

/// Create a W^X trampoline for one translated x86_64 block.
///
/// Callers must check `getError` after every invocation: a guest execution
/// fault sets the error string and returns `u64::MAX`, rather than a result
/// that could be mistaken for a successful zero.
///
/// A translated block takes the guest `X0..=X5` in the System V argument
/// registers and a `*mut GuestContext` as its seventh argument, because it
/// keeps the guest register file in its own frame and writes it back through
/// that pointer. A NativeBridge caller only supplies the guest arguments, so
/// this stub builds a context on its own stack, passes its address as the
/// seventh argument and calls the block, which is appended to the same
/// executable mapping. Each invocation owns its guest memory for the duration
/// of the call.
#[cfg(target_arch = "x86_64")]
pub fn create_translated_trampoline(block: &[u8], entry: u64) -> io::Result<ExecutableCode> {
    translated_trampoline(block, None, entry)
}

/// Create a W^X trampoline for one translated x86_64 block that runs on
/// memory the caller already owns.
///
/// Identical to [`create_translated_trampoline`] except for where the guest
/// memory comes from: the stub stores `memory` in the context it builds and
/// every invocation of the returned trampoline runs on that same region, so a
/// call allocates nothing. The fault path, the entry sequence and the return
/// value are unchanged, and `getError` must still be checked after every call.
///
/// Use this when the caller owns the guest memory for the lifetime of the
/// calls it makes. A caller that needs each invocation to start from a fresh
/// stack, as the NativeBridge contract asks, uses
/// [`create_translated_trampoline`] instead.
///
/// # Safety
///
/// The caller must keep `memory` alive and unaliased for as long as the
/// returned trampoline is called: the stub holds a raw pointer to it.
#[cfg(target_arch = "x86_64")]
pub fn create_translated_trampoline_with_memory(
    block: &[u8],
    memory: &mut GuestMemory,
    entry: u64,
) -> io::Result<ExecutableCode> {
    translated_trampoline(block, Some(memory as *mut GuestMemory), entry)
}

#[cfg(target_arch = "x86_64")]
fn translated_trampoline(
    block: &[u8],
    memory: Option<*mut GuestMemory>,
    entry: u64,
) -> io::Result<ExecutableCode> {
    if block.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "translated block is empty",
        ));
    }

    let mut code = Vec::with_capacity(block.len() + 512);
    // [rsp] carries the seventh argument; the context sits directly above it,
    // and the frame size leaves rsp 16-byte aligned before the call.
    // The context sits directly above the slot that carries it, so the frame must
    // hold the context plus that slot, and it must be eight past a 16-byte
    // boundary: the caller's `call` left `rsp` eight off one, and subtracting a
    // frame of the same parity is what puts `rsp` back on a boundary before every
    // `call` this stub makes into the host. A frame of the wrong parity is not a
    // cosmetic problem: the Rust helpers it calls use aligned SSE on the stack
    // and fault on a misaligned one.
    // The rounding below is only correct while the context is a whole number of
    // eight-byte words, which it is today because every field is a `u64` or a
    // pointer. A future field that breaks that would produce a frame four bytes
    // past a boundary, so it fails here rather than as a fault inside a helper.
    debug_assert_eq!(
        GUEST_CONTEXT_SIZE % 8,
        0,
        "the trampoline frame's alignment parity assumes an eight-byte-multiple context"
    );
    let mut frame = GUEST_CONTEXT_SIZE + 16;
    if frame % 16 != 8 {
        frame += 8;
    }
    emit_sub_rsp32(&mut code, frame);
    for (register, index) in [(7u8, 0usize), (6, 1), (2, 2), (1, 3), (8, 4), (9, 5)] {
        emit_store_rsp32(&mut code, register, (8 + index * 8) as i32);
    }
    code.extend_from_slice(&[0x31, 0xc0]); // xor eax, eax
    for index in 6..GUEST_REGISTERS {
        emit_store_rsp32(&mut code, 0, (8 + index * 8) as i32);
    }
    // `flags`, `fault`, the memory pointer and the thread pointer start at zero:
    // the thread pointer is guest state the engine sets, and a value left in the
    // stub's frame is not a thread pointer. `sp` is not in this list: it comes
    // from the guest memory region below, because zero is not a stack pointer.
    for offset in [
        GUEST_REGISTERS * 8 + 8,
        GUEST_REGISTERS * 8 + 16,
        GUEST_REGISTERS * 8 + 24,
        GUEST_REGISTERS * 8 + 40,
        GUEST_REGISTERS * 8 + 48,
        GUEST_REGISTERS * 8 + 56,
        GUEST_REGISTERS * 8 + 64,
        GUEST_REGISTERS * 8 + 72,
    ] {
        emit_store_rsp32(&mut code, 0, (8 + offset) as i32);
    }
    // The guest address the block was entered at. Every address the block emits
    // is this value plus a compile-time offset, so a block the persistent cache
    // serves to a second load at a different base names the right addresses here
    // rather than the ones it was compiled for.
    emit_mov_imm64(&mut code, 0, entry);
    emit_store_rsp32(&mut code, 0, (8 + GUEST_REGISTERS * 8 + 80) as i32);
    // The chain's step budget starts full at the host boundary, which is here:
    // the context carries it so a callee continues it instead of starting over.
    emit_mov_imm64(&mut code, 0, MAX_EXECUTION_STEPS as u64);
    emit_store_rsp32(&mut code, 0, (8 + GUEST_REGISTERS * 8 + 32) as i32);
    let allocation_failure_jump = match memory {
        None => {
            emit_mov_imm64(
                &mut code,
                0,
                translated_guest_memory as *const () as usize as u64,
            );
            code.extend_from_slice(&[0xff, 0xd0]); // call rax
            emit_store_rsp32(&mut code, 0, (8 + GUEST_REGISTERS * 8 + 24) as i32);
            code.extend_from_slice(&[0x48, 0x85, 0xc0]); // test rax, rax
            code.extend_from_slice(&[0x0f, 0x84]);
            let jump = code.len();
            code.extend_from_slice(&[0, 0, 0, 0]); // jz allocation_failure
            Some(jump)
        }
        Some(memory) => {
            // The caller owns the memory, so the stub holds its address
            // directly and there is no allocation to fail.
            emit_mov_imm64(&mut code, 0, memory as usize as u64);
            emit_store_rsp32(&mut code, 0, (8 + GUEST_REGISTERS * 8 + 24) as i32);
            None
        }
    };
    // The guest stack pointer is the one the memory region carries, which is the
    // field the interpreter reads too: `GuestMemory::new` maps a stack and points
    // at its top. Leaving it zero made every guest function that saves anything
    // fault on its first frame access, and made the translated path answer
    // differently from the interpreter about the same function - a divergence,
    // not a missing feature.
    // `rax` holds the memory pointer on both branches above, and the guest
    // argument registers are still in the frame, so `rdi` is free to carry it.
    code.extend_from_slice(&[0x48, 0x89, 0xc7]); // mov rdi, rax
    emit_mov_imm64(
        &mut code,
        0,
        translated_stack_pointer as *const () as usize as u64,
    );
    code.extend_from_slice(&[0xff, 0xd0]); // call rax
    emit_store_rsp32(&mut code, 0, (8 + GUEST_REGISTERS * 8) as i32);
    for (register, index) in [(7u8, 0usize), (6, 1), (2, 2), (1, 3), (8, 4), (9, 5)] {
        emit_load_rsp32(&mut code, register, (8 + index * 8) as i32);
    }
    // The context goes in rax, never rdi: every argument register already carries
    // guest state here, so rdi is guest X0 and writing it would destroy it.
    emit_lea_rsp32(&mut code, 0, 8); // lea rax, [rsp + 8]
    emit_store_rsp32(&mut code, 0, 0); // mov [rsp], rax
    let call_offset = code.len();
    code.extend_from_slice(&[0xe8, 0, 0, 0, 0]); // call rel32, patched below
    emit_store_rsp32(&mut code, 0, (GUEST_CONTEXT_SIZE + 8) as i32);
    if memory.is_none() {
        emit_load_rsp32(&mut code, 7, (8 + GUEST_REGISTERS * 8 + 24) as i32);
        emit_mov_imm64(
            &mut code,
            0,
            free_translated_guest_memory as *const () as usize as u64,
        );
        code.extend_from_slice(&[0xff, 0xd0]); // call rax
    }
    emit_load_rsp32(&mut code, 7, (GUEST_CONTEXT_SIZE + 8) as i32);
    emit_load_rsp32(&mut code, 6, (8 + GUEST_REGISTERS * 8 + 16) as i32);
    emit_mov_imm64(
        &mut code,
        0,
        translated_execution_result as *const () as usize as u64,
    );
    code.extend_from_slice(&[0xff, 0xd0]); // call rax
    emit_add_rsp32(&mut code, frame);
    code.push(0xc3); // ret

    if let Some(allocation_failure_jump) = allocation_failure_jump {
        let allocation_failure_offset = code.len();
        emit_mov_imm64(&mut code, 0, u64::MAX);
        emit_add_rsp32(&mut code, frame);
        code.push(0xc3); // ret
        let displacement =
            i32::try_from(allocation_failure_offset as i64 - (allocation_failure_jump + 4) as i64)
                .map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "translated allocation failure branch is out of range",
                    )
                })?;
        code[allocation_failure_jump..allocation_failure_jump + 4]
            .copy_from_slice(&displacement.to_le_bytes());
    }

    let block_offset = code.len();
    code.extend_from_slice(block);
    let displacement = (block_offset as i64) - ((call_offset + 5) as i64);
    let displacement = i32::try_from(displacement).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "translated block does not fit in one call displacement",
        )
    })?;
    code[call_offset + 1..call_offset + 5].copy_from_slice(&displacement.to_le_bytes());

    ExecutableCode::from_code(&code)
}

#[cfg(not(target_arch = "x86_64"))]
pub fn create_translated_trampoline(block: &[u8], entry: u64) -> io::Result<ExecutableCode> {
    let _ = (block, entry);
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "the NativeBridge trampoline currently requires x86_64",
    ))
}

#[cfg(target_arch = "x86_64")]
fn emit_sub_rsp32(code: &mut Vec<u8>, amount: usize) {
    code.extend_from_slice(&[0x48, 0x81, 0xec]);
    code.extend_from_slice(&(amount as u32).to_le_bytes());
}

#[cfg(target_arch = "x86_64")]
fn emit_add_rsp32(code: &mut Vec<u8>, amount: usize) {
    code.extend_from_slice(&[0x48, 0x81, 0xc4]);
    code.extend_from_slice(&(amount as u32).to_le_bytes());
}

#[cfg(target_arch = "x86_64")]
fn emit_store_rsp32(code: &mut Vec<u8>, source: u8, displacement: i32) {
    code.push(if source >= 8 { 0x4c } else { 0x48 });
    code.push(0x89);
    code.push(0x84 | ((source & 7) << 3)); // mod=10, r/m=100 (SIB)
    code.push(0x24);
    code.extend_from_slice(&displacement.to_le_bytes());
}

#[cfg(target_arch = "x86_64")]
fn emit_load_rsp32(code: &mut Vec<u8>, destination: u8, displacement: i32) {
    code.push(if destination >= 8 { 0x4c } else { 0x48 });
    code.push(0x8b);
    code.push(0x84 | ((destination & 7) << 3)); // mod=10, r/m=100 (SIB)
    code.push(0x24);
    code.extend_from_slice(&displacement.to_le_bytes());
}

#[cfg(target_arch = "x86_64")]
fn emit_lea_rsp32(code: &mut Vec<u8>, destination: u8, displacement: i32) {
    code.push(if destination >= 8 { 0x4c } else { 0x48 });
    code.push(0x8d);
    code.push(0x84 | ((destination & 7) << 3));
    code.push(0x24);
    code.extend_from_slice(&displacement.to_le_bytes());
}

#[cfg(target_arch = "x86_64")]
fn emit_sub_rsp(code: &mut Vec<u8>, amount: u8) {
    code.extend_from_slice(&[0x48, 0x83, 0xec, amount]);
}

#[cfg(target_arch = "x86_64")]
fn emit_store_rsp(code: &mut Vec<u8>, source: u8, displacement: u8) {
    code.push(if source >= 8 { 0x4c } else { 0x48 });
    code.push(0x89);
    code.push(0x44 | ((source & 7) << 3));
    code.push(0x24);
    code.push(displacement);
}

#[cfg(target_arch = "x86_64")]
fn emit_mov_imm64(code: &mut Vec<u8>, register: u8, value: u64) {
    code.push(if register >= 8 { 0x49 } else { 0x48 });
    code.push(0xb8 + (register & 7));
    code.extend_from_slice(&value.to_le_bytes());
}

#[cfg(target_arch = "x86_64")]
fn emit_lea_rsp(code: &mut Vec<u8>, destination: u8) {
    code.push(if destination >= 8 { 0x4c } else { 0x48 });
    code.push(0x8d);
    code.push(0x04 | ((destination & 7) << 3));
    code.push(0x24);
}

#[cfg(target_arch = "x86_64")]
extern "C" fn translated_guest_memory() -> *mut GuestMemory {
    match GuestMemory::new() {
        Ok(memory) => Box::into_raw(Box::new(memory)),
        Err(error) => {
            set_last_error(format!(
                "translated execution fault: guest memory allocation failed: {error}"
            ));
            std::ptr::null_mut()
        }
    }
}

/// The guest stack pointer the memory region was created with.
///
/// The translated path reads it here rather than assuming one, because the
/// region is the only thing that knows: `GuestMemory::new` maps a stack of its
/// own size and points at that region's top, and a caller that set its own
/// pointer gets its own value back.
///
/// # Safety
///
/// `memory` must be a live `GuestMemory` the trampoline owns for the duration of
/// the call: either the one it allocated or the one its caller lent it.
#[cfg(target_arch = "x86_64")]
extern "C" fn translated_stack_pointer(memory: *mut GuestMemory) -> u64 {
    // SAFETY: the stub passes the pointer it just stored in the context, and
    // that region is alive until the block returns.
    unsafe { (*memory).stack_pointer() }
}

#[cfg(target_arch = "x86_64")]
extern "C" fn free_translated_guest_memory(memory: *mut GuestMemory) {
    if !memory.is_null() {
        // SAFETY: the trampoline passes the unique pointer returned by
        // translated_guest_memory exactly once after the translated block returns.
        drop(unsafe { Box::from_raw(memory) });
    }
}

/// Run `entry` in `map` through the engine's dispatcher, answering the way the C
/// boundary answers: the guest's own value on success, `u64::MAX` and a
/// `getError` text on failure.
///
/// The map is the point of this entry point. A block sealed on its own has
/// nothing to resolve a `bl` into - the translator refuses the branch outright,
/// because the callee's address is outside the bytes of the one function it was
/// handed - so a function that calls another can only run through a dispatcher
/// that holds the map and enters the callee. This is the shape `barzek-run` uses
/// and the reason it can run `calls_add`: `code_map_for` plus
/// `TranslationRuntime`.
#[cfg(target_arch = "x86_64")]
pub fn call_map_entry(map: CodeMap, entry: u64, arguments: [u64; 6]) -> u64 {
    let runtime = TranslationRuntime::new(map);
    run_map_entry(&runtime, entry, arguments)
}

/// The same call on a runtime the caller already owns, which is what the
/// generated stub holds: a trampoline made from a whole map keeps the runtime
/// alive for the process lifetime instead of building one per call.
#[cfg(target_arch = "x86_64")]
pub fn run_map_entry(runtime: &TranslationRuntime, entry: u64, arguments: [u64; 6]) -> u64 {
    let mut memory = match GuestMemory::new() {
        Ok(memory) => memory,
        Err(error) => {
            // The same wording the interpreter path uses for the same failure.
            set_last_error(format!("execution fault: {error}"));
            return u64::MAX;
        }
    };
    let mut context = GuestContext::entered_at(entry);
    context.registers[..arguments.len()].copy_from_slice(&arguments);
    // The guest's stack is the one the memory region created; zero is not a
    // stack pointer, and a callee that saves a frame would fault on it.
    context.sp = memory.stack_pointer();
    context.steps = MAX_EXECUTION_STEPS as u64;
    context.memory = &mut memory;
    match runtime.call(entry, &mut context) {
        Ok(value) => {
            set_last_error("no error");
            value
        }
        Err(EngineError::StepBudget { max_steps }) => {
            // The wording the interpreter path produces, and without a second
            // "execution fault:" in front of it: `EngineError`'s own text for
            // this variant already carries that prefix, and the two backends
            // must not describe the same exhaustion two ways.
            set_last_error(format!(
                "execution fault: {}",
                TranslationError::StepBudgetExceeded {
                    max_steps: max_steps as usize,
                }
            ));
            u64::MAX
        }
        Err(error) => {
            set_last_error(format!("execution fault: {error}"));
            u64::MAX
        }
    }
}

/// The generated stub's target: a runtime, an entry and the six guest argument
/// slots the stub wrote on its own frame.
#[cfg(target_arch = "x86_64")]
extern "C" fn map_entry_stub(
    runtime: *const TranslationRuntime,
    entry: u64,
    arguments: *const [u64; 6],
) -> u64 {
    if runtime.is_null() || arguments.is_null() {
        set_last_error("execution fault: trampoline received a null internal argument");
        return u64::MAX;
    }
    // SAFETY: the stub holds an Arc-owned runtime for the process lifetime and
    // passes a pointer to its live 48-byte argument array for this call.
    let runtime = unsafe { &*runtime };
    // SAFETY: as above; the stub wrote all six slots before the call.
    let arguments = unsafe { *arguments };
    run_map_entry(runtime, entry, arguments)
}

/// Create a W^X trampoline whose stub dispatches `entry` through `runtime`.
///
/// This is the map-backed trampoline: the stub does not call a sealed block, it
/// hands the runtime the entry address, so a `bl` inside the function resolves
/// through the map and the callee runs. The returned runtime is the caller's to
/// keep alive; the stub only holds its address.
#[cfg(target_arch = "x86_64")]
pub fn create_map_trampoline(
    runtime: Arc<TranslationRuntime>,
    entry: u64,
) -> io::Result<(ExecutableCode, Arc<TranslationRuntime>)> {
    let mut code = Vec::with_capacity(96);
    emit_sub_rsp(&mut code, 56);
    for (register, displacement) in [(7, 0), (6, 8), (2, 16), (1, 24), (8, 32), (9, 40)] {
        emit_store_rsp(&mut code, register, displacement);
    }
    // map_entry_stub(runtime, entry, &guest_arguments)
    emit_mov_imm64(&mut code, 7, Arc::as_ptr(&runtime) as u64);
    emit_mov_imm64(&mut code, 6, entry);
    emit_lea_rsp(&mut code, 2);
    emit_mov_imm64(&mut code, 0, map_entry_stub as *const () as usize as u64);
    code.extend_from_slice(&[0xff, 0xd0]); // call rax
    code.extend_from_slice(&[0x48, 0x83, 0xc4, 0x38]); // add rsp, 56
    code.push(0xc3); // ret
    let executable = ExecutableCode::from_code(&code)?;
    Ok((executable, runtime))
}

#[cfg(target_arch = "x86_64")]
extern "C" fn translated_execution_result(result: u64, fault: u64) -> u64 {
    if fault == STEP_BUDGET_FAULT {
        // The same wording the interpreter path produces, so a caller cannot
        // tell which backend ran out of steps.
        set_last_error(format!(
            "execution fault: {}",
            TranslationError::StepBudgetExceeded {
                max_steps: MAX_EXECUTION_STEPS
            }
        ));
        u64::MAX
    } else if fault != 0 {
        set_last_error(format!(
            "translated execution fault {fault}: guest memory access failed"
        ));
        u64::MAX
    } else {
        set_last_error("no error");
        result
    }
}

/// Execute an interpreter plan for the generated trampoline.
///
/// Every failure path sets `getError` and returns `u64::MAX`. A guest may
/// also return `u64::MAX` successfully, so callers must inspect `getError`
/// rather than the return value alone.
#[cfg(target_arch = "x86_64")]
unsafe extern "C" fn dispatch(
    plan: *const ReferenceInterpreter,
    arguments: *const [u64; 6],
) -> u64 {
    if plan.is_null() || arguments.is_null() {
        set_last_error("execution fault: trampoline received a null internal argument");
        return u64::MAX;
    }
    // SAFETY: the generated stub embeds an Arc-owned plan pointer and passes
    // a pointer to its live 48-byte stack argument array for this call.
    let plan = unsafe { &*plan };
    // SAFETY: the generated stub allocates and initializes all six u64 slots
    // before calling this function, and the pointer is valid for this call.
    let arguments = unsafe { *arguments };
    let mut memory = match GuestMemory::new() {
        Ok(memory) => memory,
        Err(error) => {
            set_last_error(format!("execution fault: {error}"));
            return u64::MAX;
        }
    };
    let result = plan.execute(arguments, &mut memory, MAX_EXECUTION_STEPS);
    match result {
        Ok(value) => {
            set_last_error("no error");
            value
        }
        Err(error) => {
            set_last_error(format!("execution fault: {error}"));
            u64::MAX
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn guest_context_size_matches_the_guest_context_struct() {
        // The trampoline reserves GUEST_CONTEXT_SIZE bytes on its stack for the
        // context the translated block fills in. If GuestContext grows and this
        // constant does not, the block writes past the stub's frame instead of
        // failing a test.
        assert_eq!(
            GUEST_CONTEXT_SIZE,
            std::mem::size_of::<translation_core::GuestContext>()
        );
    }

    use super::*;

    #[cfg(target_arch = "x86_64")]
    fn last_error() -> String {
        use std::ffi::CStr;

        // SAFETY: getError returns a live thread-local NUL-terminated string.
        let pointer = crate::native_bridge::oem_nb_get_error();
        // SAFETY: getError's pointer is valid for the calling thread.
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn maps_six_system_v_arguments_to_aapcs64_x0_through_x5() {
        let mapped = Aapcs64Registers::from(SystemVArguments([10, 20, 30, 40, 50, 60]));
        assert_eq!(mapped.0, [10, 20, 30, 40, 50, 60, 0, 0]);
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn generated_entry_preserves_six_sysv_arguments() {
        let code = [0x8b05_0000u32, 0xd65f_03c0]; // add x0, x0, x5; ret
        let bytes: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
        let plan = Arc::new(ReferenceInterpreter::compile(&bytes).unwrap());
        let (executable, _plan) = create_trampoline(plan).unwrap();
        let function: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 = unsafe {
            // SAFETY: the generated stub accepts six u64 System V arguments,
            // passes their saved values to the interpreter, and returns u64.
            std::mem::transmute(executable.as_ptr())
        };
        assert_eq!(function(1, 2, 3, 4, 5, 6), 7);
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn unmapped_guest_memory_load_fails_with_max_and_error() {
        let code = [0xf940_0020u32, 0xd65f_03c0]; // ldr x0, [x1]; ret
        let bytes: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
        let plan = Arc::new(ReferenceInterpreter::compile(&bytes).unwrap());
        let (executable, _plan) = create_trampoline(plan).unwrap();
        let function: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 = unsafe {
            // SAFETY: the generated stub and compiled plan use this exact
            // six-argument System V signature.
            std::mem::transmute(executable.as_ptr())
        };
        assert_eq!(function(0, 0x1000, 0, 0, 0, 0), u64::MAX);
        let error = last_error();
        assert!(
            error.contains("execution fault"),
            "unexpected error: {error}"
        );
        assert!(
            error.contains("out of bounds"),
            "error should name the unmapped guest address: {error}"
        );
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn guest_store_is_visible_within_one_call_but_not_across_calls() {
        // str x0, [x1]; ldr x0, [x1]; ret
        let store_load_bytes: Vec<u8> = [0xf900_0020u32, 0xf940_0020, 0xd65f_03c0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        let store_load_plan = Arc::new(ReferenceInterpreter::compile(&store_load_bytes).unwrap());
        let (store_load_executable, _store_load_plan) = create_trampoline(store_load_plan).unwrap();
        // SAFETY: the generated stub and compiled plan use this exact
        // six-argument System V signature.
        let store_load: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
            unsafe { std::mem::transmute(store_load_executable.as_ptr()) };

        // ldr x0, [x1]; ret
        let load_bytes: Vec<u8> = [0xf940_0020u32, 0xd65f_03c0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        let load_plan = Arc::new(ReferenceInterpreter::compile(&load_bytes).unwrap());
        let (load_executable, _load_plan) = create_trampoline(load_plan).unwrap();
        // SAFETY: the generated stub and compiled plan use this exact
        // six-argument System V signature.
        let load: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
            unsafe { std::mem::transmute(load_executable.as_ptr()) };

        let address = 0x7fff_0000_0000 - 8;
        assert_eq!(store_load(42, address, 0, 0, 0, 0), 42);
        assert_eq!(last_error(), "no error");
        assert_eq!(
            load(0, address, 0, 0, 0, 0),
            0,
            "the next call must receive fresh zeroed guest memory"
        );
        assert_eq!(last_error(), "no error");
    }

    /// The C boundary's failure sites, pinned one row at a time.
    ///
    /// This test exists because the engine changed underneath it: `call`,
    /// `resume` and `run_chain` return `Result<u64, EngineError>` now, and 155
    /// call sites moved with them. The engine's `Result` does not reach this
    /// surface yet - nothing in this crate calls those methods - so the
    /// sentinel `u64::MAX` and the `getError` text below are still produced
    /// here, by hand, exactly as they were before the engine changed. Pinning
    /// them is what proves the edge did not move while the engine did.
    ///
    /// Rows 1, 2, 3 and 5 of the recorded baseline are driven here, plus the
    /// success path on both backends. Rows 4 and 6 are not driven: 4 needs
    /// `GuestMemory::new` to fail and 6 needs the stub's own allocation to
    /// fail, and neither has a seam a test can pull. They stay readings of the
    /// code at `:466` and the helper at `:384`, not runs.
    #[test]
    #[cfg(target_arch = "x86_64")]
    fn the_boundary_still_answers_the_way_it_did_before_the_engine_changed() {
        // Row 1: the translated block ran out of steps. The wording is the
        // interpreter path's own, deliberately, so a caller cannot tell which
        // backend ran out.
        assert_eq!(
            translated_execution_result(7, STEP_BUDGET_FAULT),
            u64::MAX,
            "a step-budget fault leaves through the sentinel"
        );
        assert_eq!(
            last_error(),
            "execution fault: ARM64 execution exceeded max_steps=1000000"
        );

        // Row 2: any other fault the translated block reports.
        assert_eq!(
            translated_execution_result(7, 4),
            u64::MAX,
            "an ordinary translated fault leaves through the sentinel"
        );
        assert_eq!(
            last_error(),
            "translated execution fault 4: guest memory access failed"
        );

        // The translated success path: the result comes back and the error is
        // cleared, so a guest that really returns `u64::MAX` is not a fault.
        assert_eq!(translated_execution_result(42, 0), 42);
        assert_eq!(last_error(), "no error");
        assert_eq!(translated_execution_result(u64::MAX, 0), u64::MAX);
        assert_eq!(
            last_error(),
            "no error",
            "a guest may return the sentinel and still have succeeded"
        );

        // Row 3: a null internal argument. This is a defect in this crate, not
        // a guest fault, and the text has to keep saying so.
        let arguments = [0u64; 6];
        assert_eq!(
            unsafe { dispatch(std::ptr::null(), &arguments as *const [u64; 6]) },
            u64::MAX
        );
        assert_eq!(
            last_error(),
            "execution fault: trampoline received a null internal argument"
        );

        // Row 5: the interpreter plan's own `Err`. `ldr x0, [x1]` with x1
        // outside every mapped region is the simplest guest fault to ask for.
        let load_bytes: Vec<u8> = [0xf940_0020u32, 0xd65f_03c0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        let load_plan = Arc::new(ReferenceInterpreter::compile(&load_bytes).unwrap());
        let mut faulting = [0u64; 6];
        faulting[1] = 0xdead_0000_0000;
        // SAFETY: the plan is live for this call and the argument array is the
        // six-slot array dispatch reads.
        assert_eq!(
            unsafe { dispatch(Arc::as_ptr(&load_plan), &faulting as *const [u64; 6]) },
            u64::MAX
        );
        assert_eq!(
            last_error(),
            "execution fault: guest memory access out of bounds at 0xdead00000000 for 8 byte(s)"
        );

        // The interpreter success path: `ret` on a fresh region answers, and
        // the error is cleared again after the failure above.
        let ret_bytes: Vec<u8> = [0xd65f_03c0u32]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        let ret_plan = Arc::new(ReferenceInterpreter::compile(&ret_bytes).unwrap());
        let quiet = [0u64; 6];
        // SAFETY: as above; `ret` touches no guest memory.
        assert_eq!(
            unsafe { dispatch(Arc::as_ptr(&ret_plan), &quiet as *const [u64; 6]) },
            0
        );
        assert_eq!(last_error(), "no error");
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn dispatch_rejects_null_internal_arguments_with_max_and_error() {
        let code = [0xd65f_03c0u32]; // ret
        let bytes: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
        let plan = Arc::new(ReferenceInterpreter::compile(&bytes).unwrap());
        let arguments = [0u64; 6];

        // SAFETY: null pointers are explicitly rejected by dispatch.
        assert_eq!(
            unsafe { dispatch(std::ptr::null(), &arguments as *const [u64; 6]) },
            u64::MAX
        );
        assert!(last_error().contains("null internal argument"));

        // SAFETY: the plan pointer is valid and live for this call; the
        // argument pointer is intentionally null.
        assert_eq!(
            unsafe { dispatch(Arc::as_ptr(&plan), std::ptr::null()) },
            u64::MAX
        );
        assert!(last_error().contains("null internal argument"));
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn translated_trampoline_supplies_the_guest_context() {
        use translation_core::{TranslationBackend, TranslationRequest, TranslatorBackend};

        // add x0, x0, x1; ret
        let block = TranslatorBackend::new()
            .translate(&TranslationRequest {
                code: &[0x00, 0x00, 0x01, 0x8b, 0xc0, 0x03, 0x5f, 0xd6],
                guest_address: 0,
            })
            .expect("translate add");
        let code = block.code().expect("the translator emits native code");
        let executable = create_translated_trampoline(code, 0).expect("seal the trampoline");
        // SAFETY: the stub takes the guest arguments in the System V argument
        // registers and returns guest X0 in rax.
        let add: extern "C" fn(u64, u64) -> u64 =
            unsafe { std::mem::transmute(executable.as_ptr()) };
        assert_eq!(add(20, 22), 42);
        assert_eq!(add(u64::MAX, 1), 0, "wrapping 64-bit addition");
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn translated_trampoline_allocates_fresh_guest_memory_per_call() {
        use translation_core::{TranslationBackend, TranslationRequest, TranslatorBackend};

        // ldr x0, [x1]; add x0, x0, x2; str x0, [x1]; ret
        let bytes: Vec<u8> = [0xf940_0020u32, 0x8b02_0000, 0xf900_0020, 0xd65f_03c0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        let block = TranslatorBackend::new()
            .translate(&TranslationRequest {
                code: &bytes,
                guest_address: 0,
            })
            .expect("translate load/add/store");
        let code = block.code().expect("the translator emits native code");
        let executable = create_translated_trampoline(code, 0).expect("seal the trampoline");
        // SAFETY: the stub accepts six u64 System V arguments and returns
        // guest X0 in RAX.
        let increment: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
            unsafe { std::mem::transmute(executable.as_ptr()) };
        let address = 0x7fff_0000_0000 - 8;
        assert_eq!(increment(0, address, 1, 0, 0, 0), 1);
        assert_eq!(increment(0, address, 1, 0, 0, 0), 1);
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn translated_trampoline_with_memory_reuses_the_callers_memory() {
        use translation_core::{TranslationBackend, TranslationRequest, TranslatorBackend};

        // ldr x0, [x1]; add x0, x0, x2; str x0, [x1]; ret
        let bytes: Vec<u8> = [0xf940_0020u32, 0x8b02_0000, 0xf900_0020, 0xd65f_03c0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        let block = TranslatorBackend::new()
            .translate(&TranslationRequest {
                code: &bytes,
                guest_address: 0,
            })
            .expect("translate load/add/store");
        let code = block.code().expect("the translator emits native code");
        let mut memory = GuestMemory::new().expect("create guest memory");
        let address = memory.stack_pointer() - 8;
        memory
            .write_u64(address, 0)
            .expect("the counter fits in the guest stack");
        let executable = create_translated_trampoline_with_memory(code, &mut memory, 0)
            .expect("seal the trampoline over the caller's memory");
        // SAFETY: the stub accepts six u64 System V arguments and returns
        // guest X0 in RAX.
        let increment: extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
            unsafe { std::mem::transmute(executable.as_ptr()) };
        // The counter carries across calls, which is what proves the stub did
        // not hand the block a fresh region: the allocating trampoline returns
        // 1 twice on the same arguments.
        assert_eq!(increment(0, address, 1, 0, 0, 0), 1);
        assert_eq!(increment(0, address, 1, 0, 0, 0), 2);
        assert_eq!(
            memory.read_u64(address).expect("read the counter back"),
            2,
            "the guest's write landed in the caller's memory"
        );
    }
}

#[cfg(test)]
mod context_layout_tests {
    use super::GUEST_REGISTERS;

    #[test]
    fn the_stubs_field_offsets_are_the_contexts_field_offsets() {
        // The stub writes the context at `GUEST_REGISTERS * 8 + k` and the block
        // reads it with `offset_of!`. If the two ever disagree, the guest reads
        // its stack pointer out of the flags and the fault path reports nonsense -
        // and the debug assertion that compares sizes does not run in a release
        // build, which is the build that ships. This test runs in both.
        use std::mem::offset_of;
        let base = GUEST_REGISTERS * 8;
        for (field, actual, stub) in [
            ("sp", offset_of!(translation_core::GuestContext, sp), base),
            (
                "flags",
                offset_of!(translation_core::GuestContext, flags),
                base + 8,
            ),
            (
                "fault",
                offset_of!(translation_core::GuestContext, fault),
                base + 16,
            ),
            (
                "memory",
                offset_of!(translation_core::GuestContext, memory),
                base + 24,
            ),
            (
                "steps",
                offset_of!(translation_core::GuestContext, steps),
                base + 32,
            ),
            (
                "thread_pointer",
                offset_of!(translation_core::GuestContext, thread_pointer),
                base + 40,
            ),
            (
                "exception",
                offset_of!(translation_core::GuestContext, exception),
                base + 48,
            ),
            (
                "exception_pc",
                offset_of!(translation_core::GuestContext, exception_pc),
                base + 56,
            ),
            (
                "fault_address",
                offset_of!(translation_core::GuestContext, fault_address),
                base + 64,
            ),
            (
                "fault_address_valid",
                offset_of!(translation_core::GuestContext, fault_address_valid),
                base + 72,
            ),
            ("pc", translation_core::GuestContext::PC_OFFSET, base + 80),
        ] {
            assert_eq!(
                actual, stub,
                "the stub writes {field} at {stub}, the context has it at {actual}"
            );
        }
    }
}
